// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
const mocks = vi.hoisted(() => ({ invoke: vi.fn(), synth: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke, convertFileSrc: (value: string) => value }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn().mockResolvedValue(() => {}) }));
vi.mock("../lib/intent", () => ({ synthWithRole: mocks.synth, goTo: vi.fn(), openInAnnot: vi.fn() }));
import { ModelsPage } from "./ModelsPage";
import { I18nProvider } from "../i18n";
let root: Root;
let container: HTMLDivElement;
const role = (name: string) => ({ id: name, name, dir: "C:/roles/" + name, lists: [] });
const view = (active: boolean) => <I18nProvider><ModelsPage active={active} /></I18nProvider>;
beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  Object.assign(window, { __TAURI_INTERNALS__: {} });
  mocks.invoke.mockReset().mockImplementation(async (cmd) => cmd === "synth_characters" ? { roles: [role("current")] } : {});
  mocks.synth.mockReset();
  container = document.createElement("div"); document.body.append(container);
  root = createRoot(container);
});
afterEach(() => { act(() => root.unmount()); container.remove(); delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__; });
describe("role library interaction", () => {
  it("does not switch to synthesis when the more button is opened", async () => {
    await act(async () => root.render(view(true)));
    const card = container.querySelector('[role="group"][aria-label="current"]')!;
    const buttons = card.querySelectorAll("button");
    const more = buttons[buttons.length - 1];
    expect(more).not.toBeNull();
    act(() => more.click());
    expect(mocks.synth).not.toHaveBeenCalled();
    act(() => (card as HTMLElement).click());
    expect(mocks.synth).not.toHaveBeenCalled();
    act(() => buttons[0].click());
    expect(mocks.synth).toHaveBeenCalledExactlyOnceWith("current");
  });
  it("ignores a delayed previous visit after returning and reloading", async () => {
    const loads: Array<(value: unknown) => void> = [];
    mocks.invoke.mockImplementation((cmd) => cmd === "synth_characters"
      ? new Promise(resolve => loads.push(resolve)) : Promise.resolve({}));
    await act(async () => root.render(view(true)));
    await act(async () => root.render(view(false)));
    await act(async () => root.render(view(true)));
    await act(async () => loads[1]({ roles: [role("new")] }));
    await act(async () => loads[0]({ roles: [role("old")] }));
    expect(container.querySelector('[aria-label="new"]')).not.toBeNull();
    expect(container.querySelector('[aria-label="old"]')).toBeNull();
  });
  it("paints the catalog cover of a community role that has no local file", async () => {
    // 社区角色包把封面留在清单里：config.json 的 cover 是远程地址、cover_exists 为 false。
    const url = "https://api.turingmirror.com/v1/community/assets/ms-a-1/cover?v=abc";
    mocks.invoke.mockImplementation((cmd) => Promise.resolve(cmd === "synth_characters"
      ? { roles: [{ ...role("community-1"), name: "阿洛娜（日语）", cover: url, cover_exists: false }] }
      : {}));
    await act(async () => root.render(view(true)));
    const art = container.querySelector('[role="group"][aria-label="阿洛娜（日语）"] > div') as HTMLElement;
    expect(art.style.backgroundImage).toContain(url);
  });
  it("keeps the generated art when the role has no cover at all", async () => {
    await act(async () => root.render(view(true)));
    const art = container.querySelector('[role="group"][aria-label="current"] > div') as HTMLElement;
    expect(art.style.backgroundImage).toBe("");
  });
});
