<script setup lang="ts">
import { computed, onMounted, reactive, ref } from "vue";
import { open } from "@tauri-apps/plugin-dialog";
import { Connection, DocumentCopy, FolderOpened, View } from "@element-plus/icons-vue";
import { backend } from "../../services/backend";
import { errorMessage } from "../../stores/app";
import { useToastStore } from "../../stores/toast";
import type {
  MenuConnectionStatus,
  MenuExportPreview,
  MenuExportSettings
} from "../../contracts/models";

const toast = useToastStore();

/** 开收一体化模板的应用 ID 与脚本版本默认值。 */
const DEFAULT_APP_ID = "5669102018905974829";
const DEFAULT_SCRIPT_VERSION = "4.5.3.0";

const form = reactive<MenuExportSettings>({
  host: "172.18.163.23",
  port: 3306,
  user: "root",
  password: "",
  database: "dev-operations",
  menuNames: "",
  appIds: "5669102018905974829",
  parentId: "",
  person: "",
  scriptVersion: "4.5.3.0",
  remark: "auth_temp_function",
  outputDir: "",
  rememberPassword: true
});

const loading = ref(false);
const testing = ref(false);
const saving = ref(false);
const preview = ref<MenuExportPreview | null>(null);
const connection = ref<MenuConnectionStatus | null>(null);
const savedPath = ref<string | null>(null);

const canExport = computed(
  () =>
    Boolean(form.menuNames.trim()) &&
    Boolean(form.appIds.trim()) &&
    Boolean(form.person.trim()) &&
    Boolean(form.outputDir.trim())
);

/** 端口可能被 el-input-number 清空，统一兜底为 3306。 */
function payload(): MenuExportSettings {
  return {
    ...form,
    host: form.host.trim(),
    port: Number(form.port) > 0 ? Number(form.port) : 3306,
    user: form.user.trim(),
    database: form.database.trim(),
    menuNames: form.menuNames.trim(),
    appIds: form.appIds.trim(),
    parentId: form.parentId.trim(),
    person: form.person.trim(),
    scriptVersion: form.scriptVersion.trim(),
    remark: form.remark.trim(),
    outputDir: form.outputDir.trim()
  };
}

onMounted(async () => {
  try {
    const saved = await backend.menuSettings();
    Object.assign(form, saved);
    // 兼容旧版本保存下来的空值：回填开收一体化模板的固定默认值
    if (!form.appIds.trim()) form.appIds = DEFAULT_APP_ID;
    if (!form.scriptVersion.trim()) form.scriptVersion = DEFAULT_SCRIPT_VERSION;
  } catch (reason) {
    toast.show(errorMessage(reason), "error", 6000);
  }
});

async function persist() {
  try {
    await backend.saveMenuSettings(payload());
  } catch (reason) {
    toast.show(errorMessage(reason), "warning", 5000);
  }
}

async function pickOutputDir() {
  const selected = await open({ directory: true, multiple: false, title: "选择脚本输出目录" });
  if (typeof selected === "string") form.outputDir = selected;
}

async function testConnection() {
  testing.value = true;
  connection.value = null;
  try {
    connection.value = await backend.testMenuConnection({
      host: form.host.trim(),
      port: Number(form.port) > 0 ? Number(form.port) : 3306,
      user: form.user.trim(),
      password: form.password,
      database: form.database.trim()
    });
    toast.show(
      connection.value.ok
        ? `连接成功：MySQL ${connection.value.serverVersion ?? ""}`.trim()
        : connection.value.message ?? "连接失败",
      connection.value.ok ? "success" : "error",
      5000
    );
    await persist();
  } catch (reason) {
    toast.show(errorMessage(reason), "error", 6000);
  } finally {
    testing.value = false;
  }
}

async function generatePreview() {
  loading.value = true;
  try {
    preview.value = await backend.previewMenuExport(payload());
    savedPath.value = null;
    await persist();
    toast.show(`预览已生成：共 ${preview.value.totalRows} 条语句记录`, "success");
  } catch (reason) {
    preview.value = null;
    toast.show(errorMessage(reason), "error", 7000);
  } finally {
    loading.value = false;
  }
}

async function generateAndSave() {
  saving.value = true;
  try {
    const result = await backend.saveMenuExport(payload());
    preview.value = result.preview;
    savedPath.value = result.filePath;
    await persist();
    toast.show(
      result.overwritten ? "脚本已生成（覆盖了同名文件）" : "脚本已生成",
      result.overwritten ? "warning" : "success",
      5000
    );
  } catch (reason) {
    toast.show(errorMessage(reason), "error", 7000);
  } finally {
    saving.value = false;
  }
}

async function reveal(path?: string) {
  const target = path ?? savedPath.value ?? preview.value?.targetPath;
  if (!target) return;
  try {
    await backend.revealExportPath(target);
  } catch (reason) {
    toast.show(errorMessage(reason), "error");
  }
}
</script>

<template>
  <div class="page">
    <div class="crumbbar">
      <strong>脚本导出</strong>
      <span class="small">运营端 MySQL 菜单 → Groovy 升级脚本</span>
      <span class="spacer" />
      <el-button :icon="Connection" :loading="testing" @click="testConnection">测试连接</el-button>
      <el-button :icon="View" :loading="loading" :disabled="!canExport" @click="generatePreview">
        生成预览
      </el-button>
      <el-button
        type="primary"
        :icon="DocumentCopy"
        :loading="saving"
        :disabled="!canExport"
        @click="generateAndSave"
      >
        生成并保存
      </el-button>
    </div>

    <div class="page-scroll">
      <div class="page-inner export-stack">
        <div class="setup-grid">
          <div class="card">
            <div class="card-head">
              <h2>数据库连接</h2>
              <span class="spacer" />
              <span class="small muted">运营端 dev-operations 库</span>
            </div>
            <div class="card-body form-grid">
              <div class="form-row">
                <label>主机</label>
                <div class="path-row">
                  <el-input v-model="form.host" placeholder="172.18.163.23" clearable />
                  <el-input-number
                    v-model="form.port"
                    :min="1"
                    :max="65535"
                    :controls="false"
                    style="width: 110px"
                  />
                </div>
              </div>
              <div class="form-row">
                <label>数据库</label>
                <el-input v-model="form.database" placeholder="dev-operations" clearable />
              </div>
              <div class="form-row">
                <label>用户名</label>
                <el-input v-model="form.user" placeholder="root" clearable />
              </div>
              <div class="form-row">
                <label>密码</label>
                <div class="path-row">
                  <el-input
                    v-model="form.password"
                    type="password"
                    show-password
                    placeholder="数据库密码"
                  />
                  <el-switch
                    v-model="form.rememberPassword"
                    inline-prompt
                    active-text="记住"
                    inactive-text="不存"
                    style="flex: 0 0 auto"
                  />
                </div>
              </div>
              <div v-if="connection" class="alert" :class="connection.ok ? 'info' : 'error'">
                <div>
                  <div>{{ connection.ok ? "连接成功" : "连接失败" }}</div>
                  <div v-if="connection.serverVersion" class="small">
                    MySQL {{ connection.serverVersion }}
                  </div>
                  <div v-if="connection.message" class="small">{{ connection.message }}</div>
                </div>
              </div>
              <div class="small muted">
                只读查询 <code>auth_temp_function</code> 等 7 张表，不会向数据库写入任何内容。
                密码仅保存在本机应用数据目录的 SQLite 中。
              </div>
            </div>
          </div>

          <div class="card">
            <div class="card-head">
              <h2>导出参数</h2>
              <span class="spacer" />
              <span class="small muted">对应原 Python 脚本的配置区</span>
            </div>
            <div class="card-body form-grid">
              <div class="form-row">
                <label>菜单名称</label>
                <el-input
                  v-model="form.menuNames"
                  placeholder="请输入菜单名称"
                  clearable
                />
              </div>
              <div class="form-row">
                <label>应用 ID</label>
                <el-input
                  v-model="form.appIds"
                  placeholder="开收一体化模板固定值，多个用逗号分隔"
                  clearable
                />
              </div>
              <div class="form-row">
                <label>父级菜单ID</label>
                <el-input
                  v-model="form.parentId"
                  placeholder="留空则不限制父级（auth_temp_function.parent_id）"
                  clearable
                />
              </div>
              <div class="form-row">
                <label>人员姓名</label>
                <el-input v-model="form.person" placeholder="用于脚本文件名，例如 张三" clearable />
              </div>
              <div class="form-row">
                <label>脚本版本</label>
                <div class="path-row">
                  <el-input v-model="form.scriptVersion" placeholder="4.5.3.0" style="width: 130px" />
                  <el-input v-model="form.remark" placeholder="备注，默认 auth_temp_function" />
                </div>
              </div>
              <div class="form-row">
                <label>输出目录</label>
                <div class="path-row">
                  <el-input v-model="form.outputDir" placeholder="脚本生成的目录" clearable />
                  <el-button :icon="FolderOpened" @click="pickOutputDir">选择</el-button>
                </div>
              </div>
              <div class="small muted">
                文件名遵循归档规范：<code>{{ form.person || "姓名" }}_01__{{ form.remark || "备注" }}_TDSQL_[{{
                  form.scriptVersion || "版本"
                }}].groovy</code>，同名文件会被覆盖。
              </div>
            </div>
          </div>
        </div>

        <div class="card">
          <div class="card-head">
            <h2>生成结果</h2>
            <span class="spacer" />
            <span v-if="preview" class="small muted">
              共 {{ preview.totalRows }} 条（含 DELETE / INSERT）
            </span>
            <el-button
              v-if="savedPath || preview"
              :icon="FolderOpened"
              size="small"
              @click="reveal()"
            >
              打开目录
            </el-button>
          </div>
          <div class="card-body">
            <div v-if="!preview" class="empty-state" style="padding: 26px">
              <div>填写连接与导出参数后点击「生成预览」。</div>
            </div>
            <div v-else class="export-result">
              <div class="meta-list">
                <div>
                  <span class="k">目标文件</span>
                  <span class="mono-path" :title="preview.targetPath">{{ preview.targetPath }}</span>
                </div>
                <div>
                  <span class="k">查询条件</span>
                  <span class="mono-path">{{ preview.whereClause }}</span>
                </div>
                <div>
                  <span class="k">守卫记录</span>
                  <span class="mono-path">rec_id = {{ preview.guardRecId }}</span>
                </div>
              </div>

              <div class="status-strip" style="margin-top: 10px">
                <span v-for="item in preview.tables" :key="item.table" class="pill" :class="item.rows ? 'info' : 'warn'">
                  {{ item.table }} · {{ item.rows }}
                </span>
              </div>

              <ul v-if="preview.warnings.length" class="issue-list" style="margin-top: 10px">
                <li v-for="warning in preview.warnings" :key="warning" class="issue warning">
                  {{ warning }}
                </li>
              </ul>

              <div v-if="savedPath" class="alert info" style="margin-top: 10px">
                <div>脚本已写入：{{ savedPath }}</div>
              </div>

              <pre class="detail-pre export-pre">{{ preview.content }}</pre>
            </div>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.export-stack {
  display: grid;
  gap: 14px;
}
.export-result {
  display: grid;
  gap: 4px;
}
.export-pre {
  flex: none;
  margin-top: 12px;
  max-height: 460px;
  min-height: 160px;
  overflow: auto;
}
</style>
