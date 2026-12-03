// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { ApiSection } from "./ApiSection";
import { t, setTLocale } from "../i18n/t";
import "../test/dom";

const bridge = vi.hoisted(() => vi.fn());
vi.mock("../lib/invoke", () => ({ invoke: bridge }));

afterEach(() => { bridge.mockReset(); });

it("shows and copies the native bearer key beside the enabled API settings", async () => {
  setTLocale("zh-CN");
  const status = { enabled: true, running: true, port: 9881, url: "http://127.0.0.1:9881/v1", error: null, api_key: "test-settings-secret" };
  bridge.mockImplementation((command: string) => Promise.resolve(command === "api_mcp_path" ? null : status));
  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  try {
    await act(async () => { root.render(<ApiSection />); });
    expect(host.textContent).toContain(t("s.openaiApiKey"));
    expect(host.textContent).toContain(status.api_key);
    const copy = [...host.querySelectorAll("button")].find(button => button.textContent === t("s.openaiCopyKey"));
    expect(copy).toBeDefined();
    await act(async () => { copy!.click(); });
    expect(writeText).toHaveBeenCalledWith(status.api_key);
    expect(bridge).toHaveBeenCalledWith("openai_api_status");
  } finally {
    await act(async () => { root.unmount(); });
    host.remove();
  }
});

it("does not display a retained key while the API is disabled", async () => {
  const status = { enabled: false, running: false, port: 9881, url: "http://127.0.0.1:9881/v1", error: null, api_key: "test-settings-secret" };
  bridge.mockImplementation((command: string) => Promise.resolve(command === "api_mcp_path" ? null : status));
  const host = document.createElement("div");
  const root = createRoot(host);
  try {
    await act(async () => { root.render(<ApiSection />); });
    expect(host.textContent).not.toContain("test-settings-secret");
    expect(host.textContent).not.toContain(t("s.openaiCopyKey"));
  } finally {
    await act(async () => { root.unmount(); });
  }
});
