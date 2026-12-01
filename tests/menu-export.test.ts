import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import MenuExportView from "../src/features/export/MenuExportView.vue";
import type { MenuExportSettings } from "../src/contracts/models";

const invokeMock = vi.mocked(invoke);

function settings(overrides: Partial<MenuExportSettings> = {}): MenuExportSettings {
  return {
    host: "172.18.163.23",
    port: 3306,
    user: "root",
    password: "",
    database: "dev-operations",
    menuNames: "",
    appIds: "",
    parentId: "",
    person: "",
    scriptVersion: "4.6.2.0",
    remark: "auth_temp_function",
    outputDir: "",
    rememberPassword: true,
    ...overrides
  };
}

describe("MenuExportView", () => {
  beforeEach(() => {
    invokeMock.mockReset();
  });

  it("loads saved settings and keeps export buttons disabled until required fields are filled", async () => {
    invokeMock.mockResolvedValue(settings());
    const wrapper = mount(MenuExportView);
    await flushPromises();

    expect(invokeMock).toHaveBeenCalledWith("get_menu_export_settings", undefined);
    expect(wrapper.text()).toContain("数据库连接");
    expect(wrapper.text()).toContain("导出参数");

    const previewButton = wrapper
      .findAll("button")
      .find((button) => button.text().includes("生成预览"));
    expect(previewButton?.attributes("disabled")).toBeDefined();
  });

  it("falls back to the 开收一体化 template defaults when saved settings are empty", async () => {
    invokeMock.mockResolvedValue(settings({ appIds: "", scriptVersion: "" }));
    const wrapper = mount(MenuExportView);
    await flushPromises();

    const values = wrapper
      .findAll("input")
      .map((input) => (input.element as HTMLInputElement).value);
    expect(values).toContain("5669102018905974829");
    expect(values).toContain("4.5.3.0");
  });

  it("enables export when the required parameters are present and shows the generated preview", async () => {
    invokeMock.mockImplementation(async (command: string) => {
      if (command === "get_menu_export_settings") {
        return settings({
          menuNames: "空间使用费管理",
          appIds: "5669102018905974829",
          person: "赖伟其",
          outputDir: "D:\\tmp\\agent"
        });
      }
      if (command === "preview_menu_export") {
        return {
          fileName: "2026-12-01_赖伟其_01__auth_temp_function_TDSQL_[4.6.2.0].groovy",
          targetPath:
            "D:\\tmp\\agent\\2026-12-01_赖伟其_01__auth_temp_function_TDSQL_[4.6.2.0].groovy",
          content: "// SAAS 开收一体模板 新增 {空间使用费管理}菜单",
          tables: [{ table: "auth_temp_function", rows: 1 }],
          totalRows: 2,
          guardRecId: "1001",
          whereClause: "name IN ('空间使用费管理')",
          warnings: []
        };
      }
      return {};
    });

    const wrapper = mount(MenuExportView);
    await flushPromises();

    const previewButton = wrapper
      .findAll("button")
      .find((button) => button.text().includes("生成预览"));
    expect(previewButton?.attributes("disabled")).toBeUndefined();
    await previewButton?.trigger("click");
    await flushPromises();

    expect(invokeMock).toHaveBeenCalledWith("preview_menu_export", {
      input: {
        config: expect.objectContaining({
          menuNames: "空间使用费管理",
          appIds: "5669102018905974829"
        })
      }
    });
    expect(wrapper.text()).toContain("auth_temp_function · 1");
    expect(wrapper.text()).toContain("共 2 条");
  });
});
