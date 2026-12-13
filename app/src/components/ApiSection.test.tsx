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

it("copies the existing API address and ignores obsolete key metadata", async () => {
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
    expect(host.textContent).not.toContain(status.api_key);
    const copy = [...host.querySelectorAll("button")].find(button => button.textContent === t("api.copyUrl"));
    expect(copy).toBeDefined();
    await act(async () => { copy!.click(); });
    expect(writeText).toHaveBeenCalledWith(status.url);
    expect(bridge).toHaveBeenCalledWith("openai_api_status");
  } finally {
    await act(async () => { root.unmount(); });
    host.remove();
  }
});

it("enables the API using the existing port without credential setup", async () => {
  let status = { enabled: false, running: false, port: 9881, url: "http://127.0.0.1:9881/v1", error: null };
  bridge.mockImplementation((command: string, args?: { enabled: boolean }) => {
    if (command === "openai_api_set") status = { ...status, enabled: args!.enabled, running: args!.enabled };
    return Promise.resolve(command === "api_mcp_path" ? null : status);
  });
  const host = document.createElement("div");
  const root = createRoot(host);
  try {
    await act(async () => { root.render(<ApiSection />); });
    const toggle = host.querySelector<HTMLInputElement>('input[role="switch"]');
    expect(toggle?.getAttribute("aria-label")).toBe(t("api.openai"));
    expect(toggle?.checked).toBe(false);
    await act(async () => { toggle!.click(); });
    expect(bridge).toHaveBeenCalledWith("openai_api_set", { enabled: true, port: 9881 });
    expect(toggle?.checked).toBe(true);
    expect(host.textContent).toContain(status.url);
  } finally {
    await act(async () => { root.unmount(); });
  }
});
