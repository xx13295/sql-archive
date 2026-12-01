//! 菜单脚本导出：把运营端 MySQL 中已配置好的 SaaS 菜单（auth_temp_* 系列表）
//! 导出成可直接放入 Flyway 目录的 Groovy 升级脚本。
//!
//! 该能力由 `create_saas_menu_agent.py` 迁移而来，查询范围、DELETE/INSERT 顺序、
//! 脚本头尾结构均与 Python 版本保持一致，便于与历史脚本逐字比对。

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Local;
use mysql::consts::ColumnType;
use mysql::prelude::*;
use mysql::{Conn, OptsBuilder, Value};

use crate::error::{AppError, AppResult};
use crate::models::{
    MenuConnectionStatus, MenuDbConfig, MenuExportPreview, MenuExportResult, MenuExportSettings,
    MenuExportTableStat,
};
use crate::util::{atomic_write, to_display};

/// 导出脚本涉及的表，顺序与 Python 版本一致。
const TABLE_FUNCTION: &str = "auth_temp_function";
const TABLE_FUNCTION_ITEM: &str = "auth_temp_function_item";
const TABLE_FUNCTION_PRODUCT: &str = "auth_temp_function_product";
const TABLE_APPLICATION_FUNCTION: &str = "auth_temp_application_function";
const TABLE_PERMISSION: &str = "auth_temp_permission";
const TABLE_PERMISSION_ITEM: &str = "auth_temp_permission_item";
const TABLE_GROUP_PERMISSION: &str = "auth_temp_group_permission";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const IO_TIMEOUT: Duration = Duration::from_secs(120);

/// 测试数据库连通性，失败时把原因放进 message 而不是抛出异常。
pub fn test_connection(config: &MenuDbConfig) -> MenuConnectionStatus {
    match connect(config) {
        Ok(mut conn) => {
            let version: Option<String> = conn.query_first("SELECT VERSION()").ok().flatten();
            MenuConnectionStatus {
                ok: true,
                server_version: version,
                message: None,
            }
        }
        Err(error) => MenuConnectionStatus {
            ok: false,
            server_version: None,
            message: Some(error.message),
        },
    }
}

/// 只生成内容，不落盘。
pub fn preview(settings: &MenuExportSettings) -> AppResult<MenuExportPreview> {
    build(settings)
}

/// 生成内容并写入输出目录。
pub fn export(settings: &MenuExportSettings) -> AppResult<MenuExportResult> {
    let preview = build(settings)?;
    let target = PathBuf::from(&preview.target_path);
    let overwritten = target.exists();
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|error| AppError::io("创建导出目录失败", error))?;
    }
    atomic_write(&target, preview.content.as_bytes())?;
    Ok(MenuExportResult {
        file_path: preview.target_path.clone(),
        overwritten,
        preview,
    })
}

fn build(settings: &MenuExportSettings) -> AppResult<MenuExportPreview> {
    validate(settings)?;

    let names = split_list(&settings.menu_names);
    let app_ids = split_list(&settings.app_ids);
    let parent_id = settings.parent_id.trim().to_string();

    let mut conn = connect(&MenuDbConfig::from(settings))?;
    let mut statements: Vec<String> = Vec::new();
    let mut stats: Vec<MenuExportTableStat> = Vec::new();
    let mut total_rows = 0usize;
    let mut warnings: Vec<String> = Vec::new();

    let mut where_clauses = vec![format!(
        "name IN ({})",
        names
            .iter()
            .map(|name| quote_text(name))
            .collect::<Vec<_>>()
            .join(",")
    )];
    if !parent_id.is_empty() {
        where_clauses.push(format!("parent_id = {}", quote_text(&parent_id)));
    } else {
        warnings.push("未填写父级菜单 ID，将按菜单名称在全库匹配。".into());
    }
    let conditions = where_clauses.join(" AND ");

    // 1. auth_temp_function：先按 deleted = 0 取正式菜单
    let function_sql =
        format!("SELECT * FROM {TABLE_FUNCTION} WHERE {conditions} AND deleted = 0 ");
    let function_rows = collect(
        &mut conn,
        &function_sql,
        TABLE_FUNCTION,
        &mut statements,
        &mut stats,
        &mut total_rows,
    )?;
    if function_rows == 0 {
        warnings.push(format!(
            "auth_temp_function 未查到 deleted = 0 的菜单（名称：{}）。",
            settings.menu_names
        ));
    }

    // 2. 取 function_id 列表（与 Python 版本一致，此处不再附加 deleted 条件）
    let function_ids = query_column(
        &mut conn,
        &format!("SELECT rec_id FROM {TABLE_FUNCTION} WHERE {conditions}"),
        "查询菜单 ID 失败",
    )?;
    if function_ids.is_empty() {
        return Err(AppError::user(
            "MENU_NOT_FOUND",
            format!(
                "未找到匹配的菜单，请检查菜单名称「{}」与父级菜单 ID 是否正确。",
                settings.menu_names
            ),
        ));
    }
    let guard_rec_id = function_ids[0].clone();
    let function_ids_str = function_ids
        .iter()
        .map(|id| quote_text(id))
        .collect::<Vec<_>>()
        .join(",");
    let app_ids_str = app_ids
        .iter()
        .map(|id| quote_text(id))
        .collect::<Vec<_>>()
        .join(",");

    let child_queries: Vec<(&str, String)> = vec![
        (
            TABLE_FUNCTION_ITEM,
            format!("SELECT * FROM {TABLE_FUNCTION_ITEM} WHERE function_id IN ({function_ids_str})"),
        ),
        (
            TABLE_FUNCTION_PRODUCT,
            format!(
                "SELECT * FROM {TABLE_FUNCTION_PRODUCT} WHERE function_id IN ({function_ids_str})"
            ),
        ),
        (
            TABLE_APPLICATION_FUNCTION,
            format!(
                "SELECT * FROM {TABLE_APPLICATION_FUNCTION} WHERE function_id IN ({function_ids_str}) AND app_id IN ({app_ids_str})"
            ),
        ),
        (
            TABLE_PERMISSION,
            format!(
                "SELECT * FROM {TABLE_PERMISSION} WHERE function_id IN ({function_ids_str}) AND app_id IN ({app_ids_str})"
            ),
        ),
        (
            TABLE_PERMISSION_ITEM,
            format!(
                "SELECT * FROM {TABLE_PERMISSION_ITEM} WHERE permission_id IN (\
                 SELECT rec_id FROM {TABLE_PERMISSION} \
                 WHERE function_id IN ({function_ids_str}) AND app_id IN ({app_ids_str}))"
            ),
        ),
        (
            TABLE_GROUP_PERMISSION,
            format!(
                "SELECT * FROM {TABLE_GROUP_PERMISSION} WHERE permission_id IN (\
                 SELECT rec_id FROM {TABLE_PERMISSION} \
                 WHERE function_id IN ({function_ids_str}) AND app_id IN ({app_ids_str}))"
            ),
        ),
    ];

    for (table, sql) in child_queries {
        let rows = collect(
            &mut conn,
            &sql,
            table,
            &mut statements,
            &mut stats,
            &mut total_rows,
        )?;
        if rows == 0 {
            warnings.push(format!("{table} 没有匹配记录，脚本中将不含该表语句。"));
        }
    }

    let today = Local::now().format("%Y-%m-%d").to_string();
    let file_name = script_file_name(&today, settings);
    let output_dir = settings.output_dir.trim();
    let target_path = to_display(&Path::new(output_dir).join(&file_name));
    let content = render_script(
        settings,
        &today,
        &guard_rec_id,
        &statements,
        &app_ids_str,
    );

    Ok(MenuExportPreview {
        file_name,
        target_path,
        content,
        tables: stats,
        total_rows,
        guard_rec_id,
        where_clause: conditions,
        warnings,
    })
}

/// 查询单表并追加 DELETE / INSERT 语句，返回该表命中行数。
fn collect(
    conn: &mut Conn,
    sql: &str,
    table: &str,
    statements: &mut Vec<String>,
    stats: &mut Vec<MenuExportTableStat>,
    total_rows: &mut usize,
) -> AppResult<usize> {
    let mut result = conn
        .query_iter(sql)
        .map_err(|error| db_error(&format!("查询 {table} 失败"), error))?;

    let columns: Vec<mysql::Column> = result.columns().as_ref().to_vec();
    if columns.is_empty() {
        return Err(AppError::user(
            "DB_EMPTY_RESULT",
            format!("{table} 查询没有返回列信息，请确认表结构。"),
        ));
    }
    let names: Vec<String> = columns
        .iter()
        .map(|column| column.name_str().to_string())
        .collect();
    let types: Vec<ColumnType> = columns.iter().map(|column| column.column_type()).collect();

    let mut rows: Vec<Vec<Value>> = Vec::new();
    for row in result.by_ref() {
        rows.push(row.map_err(|error| db_error(&format!("读取 {table} 数据失败"), error))?.unwrap());
    }
    drop(result);

    let row_count = rows.len();
    *total_rows += row_count;
    stats.push(MenuExportTableStat {
        table: table.to_string(),
        rows: row_count,
    });
    if row_count == 0 {
        return Ok(0);
    }

    // 与 Python 版本一致：命中 rec_id 时先写 DELETE，保证脚本可重复执行
    if let Some(index) = names.iter().position(|name| name == "rec_id") {
        let rec_ids: Vec<String> = rows
            .iter()
            .filter_map(|row| row.get(index))
            .map(format_rec_id)
            .collect();
        if !rec_ids.is_empty() {
            statements.push(format!(
                "DELETE FROM {table} WHERE rec_id IN ({});",
                rec_ids.join(",")
            ));
            *total_rows += 1;
        }
    }

    let column_list = names.join(", ");
    for row in &rows {
        let values: Vec<String> = row
            .iter()
            .enumerate()
            .map(|(index, value)| format_value(value, types[index]))
            .collect();
        statements.push(format!(
            "INSERT INTO {table} ({column_list}) VALUES ({});",
            values.join(", ")
        ));
    }

    Ok(row_count)
}

/// 读取单列结果，统一按文本处理，避免 rec_id 为数字类型时转换失败。
fn query_column(conn: &mut Conn, sql: &str, context: &str) -> AppResult<Vec<String>> {
    let mut result = conn.query_iter(sql).map_err(|error| db_error(context, error))?;
    let mut values: Vec<String> = Vec::new();
    for row in result.by_ref() {
        let row = row.map_err(|error| db_error(context, error))?;
        if let Some(value) = row.as_ref(0) {
            values.push(format_rec_id(value));
        }
    }
    drop(result);
    Ok(values)
}

fn connect(config: &MenuDbConfig) -> AppResult<Conn> {
    if config.host.trim().is_empty() {
        return Err(AppError::user("DB_HOST_EMPTY", "请填写数据库主机地址。"));
    }
    let database = config.database.trim();
    let opts = OptsBuilder::new()
        .ip_or_hostname(Some(config.host.trim()))
        .tcp_port(if config.port == 0 { 3306 } else { config.port })
        .user(Some(config.user.trim()))
        .pass(Some(config.password.clone()))
        .db_name(if database.is_empty() {
            None
        } else {
            Some(database.to_string())
        })
        .prefer_socket(false)
        .tcp_connect_timeout(Some(CONNECT_TIMEOUT))
        .read_timeout(Some(IO_TIMEOUT))
        .write_timeout(Some(IO_TIMEOUT));
    Conn::new(opts).map_err(|error| {
        AppError::user(
            "DB_CONNECT_FAILED",
            format!(
                "连接数据库失败（{}:{}）：{error}",
                config.host.trim(),
                config.port
            ),
        )
    })
}

fn validate(settings: &MenuExportSettings) -> AppResult<()> {
    if settings.menu_names.trim().is_empty() {
        return Err(AppError::user("MENU_NAMES_EMPTY", "请填写要导出的菜单名称。"));
    }
    if settings.app_ids.trim().is_empty() {
        return Err(AppError::user(
            "APP_IDS_EMPTY",
            "请填写应用 ID（用于 UPDATE auth_temp_application）。",
        ));
    }
    if settings.person.trim().is_empty() {
        return Err(AppError::user("PERSON_EMPTY", "请填写人员姓名，用于脚本文件名。"));
    }
    if settings.output_dir.trim().is_empty() {
        return Err(AppError::user("OUTPUT_DIR_EMPTY", "请选择脚本输出目录。"));
    }
    Ok(())
}

fn split_list(raw: &str) -> Vec<String> {
    raw.split([',', '，'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

fn quote_text(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// 与 Python `format_bit_value` 一致：BIT 输出 b'0'/b'1'，其余非空值统一加单引号。
fn format_value(value: &Value, column_type: ColumnType) -> String {
    if matches!(value, Value::NULL) {
        return "NULL".to_string();
    }
    if column_type == ColumnType::MYSQL_TYPE_BIT {
        let on = match value {
            Value::Bytes(bytes) => bytes.iter().any(|byte| *byte != 0),
            Value::Int(number) => *number != 0,
            Value::UInt(number) => *number != 0,
            Value::Float(number) => *number != 0.0,
            Value::Double(number) => *number != 0.0,
            _ => true,
        };
        return format!("b'{}'", if on { 1 } else { 0 });
    }
    match value {
        Value::Bytes(bytes) => quote_text(&String::from_utf8_lossy(bytes)),
        Value::Int(number) => format!("'{number}'"),
        Value::UInt(number) => format!("'{number}'"),
        Value::Float(number) => format!("'{}'", python_float(*number as f64)),
        Value::Double(number) => format!("'{}'", python_float(*number)),
        Value::Date(year, month, day, hour, minute, second, _) => {
            if column_type == ColumnType::MYSQL_TYPE_DATE {
                format!("'{year:04}-{month:02}-{day:02}'")
            } else {
                format!("'{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}'")
            }
        }
        Value::Time(negative, days, hours, minutes, seconds, _) => {
            let total_hours = (*days as i64) * 24 + i64::from(*hours);
            let sign = if *negative { "-" } else { "" };
            format!("'{sign}{total_hours:02}:{minutes:02}:{seconds:02}'")
        }
        Value::NULL => "NULL".to_string(),
    }
}

fn format_rec_id(value: &Value) -> String {
    match value {
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes).to_string(),
        Value::Int(number) => number.to_string(),
        Value::UInt(number) => number.to_string(),
        other => format_value(other, ColumnType::MYSQL_TYPE_VAR_STRING)
            .trim_matches('\'')
            .to_string(),
    }
}

fn python_float(value: f64) -> String {
    let text = format!("{value}");
    if text.contains(['.', 'e', 'E']) || text.contains("inf") || text.contains("NaN") {
        text
    } else {
        format!("{text}.0")
    }
}

fn script_file_name(today: &str, settings: &MenuExportSettings) -> String {
    let remark = sanitize_segment(settings.remark.trim());
    let remark = if remark.is_empty() {
        "auth_temp_function".to_string()
    } else {
        remark
    };
    let person = sanitize_segment(settings.person.trim());
    let version = sanitize_segment(settings.script_version.trim());
    let version = if version.is_empty() {
        "4.6.2.0".to_string()
    } else {
        version
    };
    format!("{today}_{person}_01__{remark}_TDSQL_[{version}].groovy")
}

fn sanitize_segment(raw: &str) -> String {
    raw.chars()
        .map(|ch| match ch {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            ch if ch.is_control() => '_',
            ch => ch,
        })
        .collect()
}

fn render_script(
    settings: &MenuExportSettings,
    today: &str,
    guard_rec_id: &str,
    statements: &[String],
    app_ids_str: &str,
) -> String {
    let mut out = String::with_capacity(statements.len() * 220 + 512);
    out.push_str(&format!(
        "// SAAS 开收一体模板 新增 {{{}}}菜单\n",
        settings.menu_names.trim()
    ));
    out.push_str(&format!("// {today} {}\n", settings.person.trim()));
    out.push_str(&format!(
        "if (notExist(\"select * from auth_temp_function where REC_ID = ?\", [\"{guard_rec_id}\"])) {{\n"
    ));
    out.push_str("\texecuteMultiCommand(\"\"\"\n\n");
    for statement in statements {
        out.push_str(&format!("\t\t{statement}\n"));
    }
    out.push('\n');
    out.push_str(&format!(
        "\t\tUPDATE auth_temp_application set template_version=template_version+0.01 where rec_id={app_ids_str};\n"
    ));
    out.push_str("\t\tUPDATE auth_temp_function_version set template_version=template_version+0.01;\n\n");
    out.push_str("\t\"\"\")\n");
    out.push_str("}\n");
    out
}

fn db_error(context: &str, error: mysql::Error) -> AppError {
    AppError::user("DB_ERROR", format!("{context}：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mysql::Value;

    fn settings() -> MenuExportSettings {
        MenuExportSettings {
            host: "127.0.0.1".into(),
            port: 3306,
            user: "root".into(),
            password: String::new(),
            database: "dev-operations".into(),
            menu_names: "空间使用费管理".into(),
            app_ids: "5669102018905974829".into(),
            parent_id: "5785492368452431298".into(),
            person: "赖伟其".into(),
            script_version: "4.6.2.0".into(),
            remark: "auth_temp_function".into(),
            output_dir: "D:\\tmp\\agent".into(),
            remember_password: true,
        }
    }

    #[test]
    fn splits_menu_names_by_halfwidth_and_fullwidth_comma() {
        assert_eq!(split_list(" a , b，c ,, "), vec!["a", "b", "c"]);
    }

    #[test]
    fn escapes_single_quotes_in_text_values() {
        assert_eq!(
            format_value(
                &Value::Bytes(b"O'Brien".to_vec()),
                ColumnType::MYSQL_TYPE_VAR_STRING
            ),
            "'O''Brien'"
        );
    }

    #[test]
    fn formats_bit_and_numeric_values_like_python_script() {
        assert_eq!(
            format_value(&Value::Bytes(vec![1]), ColumnType::MYSQL_TYPE_BIT),
            "b'1'"
        );
        assert_eq!(
            format_value(&Value::Bytes(vec![0]), ColumnType::MYSQL_TYPE_BIT),
            "b'0'"
        );
        assert_eq!(
            format_value(&Value::Int(12), ColumnType::MYSQL_TYPE_LONGLONG),
            "'12'"
        );
        assert_eq!(
            format_value(&Value::Double(1.5), ColumnType::MYSQL_TYPE_DOUBLE),
            "'1.5'"
        );
        assert_eq!(
            format_value(&Value::Double(2.0), ColumnType::MYSQL_TYPE_DOUBLE),
            "'2.0'"
        );
        assert_eq!(
            format_value(&Value::NULL, ColumnType::MYSQL_TYPE_VAR_STRING),
            "NULL"
        );
    }

    #[test]
    fn renders_groovy_wrapper_like_python_script() {
        let content = render_script(
            &settings(),
            "2026-12-01",
            "1001",
            &["INSERT INTO auth_temp_function (rec_id) VALUES ('1001');".to_string()],
            "'5669102018905974829'",
        );
        let expected = concat!(
            "// SAAS 开收一体模板 新增 {空间使用费管理}菜单\n",
            "// 2026-12-01 赖伟其\n",
            "if (notExist(\"select * from auth_temp_function where REC_ID = ?\", [\"1001\"])) {\n",
            "\texecuteMultiCommand(\"\"\"\n",
            "\n",
            "\t\tINSERT INTO auth_temp_function (rec_id) VALUES ('1001');\n",
            "\n",
            "\t\tUPDATE auth_temp_application set template_version=template_version+0.01 where rec_id='5669102018905974829';\n",
            "\t\tUPDATE auth_temp_function_version set template_version=template_version+0.01;\n",
            "\n",
            "\t\"\"\")\n",
            "}\n"
        );
        assert_eq!(content, expected);
    }

    #[test]
    fn builds_archive_style_file_name() {
        let name = script_file_name("2026-12-01", &settings());
        assert_eq!(
            name,
            "2026-12-01_赖伟其_01__auth_temp_function_TDSQL_[4.6.2.0].groovy"
        );
    }

    #[test]
    fn default_settings_use_kaishou_template_app_id_and_version() {
        let defaults = MenuExportSettings::default();
        assert_eq!(defaults.app_ids, "5669102018905974829");
        assert_eq!(defaults.script_version, "4.5.3.0");
    }

    #[test]
    fn rejects_missing_required_fields() {
        let mut broken = settings();
        broken.menu_names = "  ".into();
        assert_eq!(validate(&broken).unwrap_err().code, "MENU_NAMES_EMPTY");
        let mut broken = settings();
        broken.person = "".into();
        assert_eq!(validate(&broken).unwrap_err().code, "PERSON_EMPTY");
    }
}
