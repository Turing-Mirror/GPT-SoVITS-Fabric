// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
const mocks = vi.hoisted(() => ({ invoke: vi.fn(), synth: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke, convertFileSrc: (value: string) => value }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn().mockResolvedValue(() => {}) }));
vi.mock("../lib/intent", () => ({ synthWithRole: mocks.synth, goTo: vi.fn(), openInAnnot: vi.fn() }));
import { NoticeProvider, Notices } from "trm-ui";
import { ModelsPage } from "./ModelsPage";
import { I18nProvider } from "../i18n";
let root: Root;
let container: HTMLDivElement;
const role = (name: string) => ({ id: name, name, dir: "C:/roles/" + name, lists: [] });
const view = (active: boolean) => <I18nProvider><NoticeProvider><ModelsPage active={active} /><Notices /></NoticeProvider></I18nProvider>;
beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  Object.assign(window, { __TAURI_INTERNALS__: {} });
  mocks.invoke.mockReset().mockImplementation(async (cmd) => cmd === "synth_characters" ? { roles: [role("current")] } : {});
  mocks.synth.mockReset();
  container = document.createElement("div"); document.body.append(container);
  root = createRoot(container);
});
afterEach(() => { act(() => root.unmount()); vi.useRealTimers(); container.remove(); delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__; });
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
    const cached = "C:/User_Data/cover_cache/community.jpg";
    mocks.invoke.mockImplementation((cmd) => Promise.resolve(cmd === "synth_characters"
      ? { roles: [{ ...role("community-1"), name: "阿洛娜（日语）", cover: url, cover_exists: false }] }
      : cmd === "cover_resolve_many" ? { [url]: cached } : {}));
    await act(async () => root.render(view(true)));
    await act(async () => { await new Promise(resolve => setTimeout(resolve, 0)); });
    const art = container.querySelector('[role="group"][aria-label="阿洛娜（日语）"] > div') as HTMLElement;
    expect(art.style.backgroundImage).toContain(cached);
    expect(art.style.backgroundImage).not.toContain(url);
  });
  it("keeps the generated art when the role has no cover at all", async () => {
    await act(async () => root.render(view(true)));
    const art = container.querySelector('[role="group"][aria-label="current"] > div') as HTMLElement;
    expect(art.style.backgroundImage).toBe("");
  });
  it("keeps generated art on a failed cache download, then displays the existing retry's result", async () => {
    vi.useFakeTimers();
    const url = "https://api.turingmirror.com/v1/community/assets/retry/cover";
    const cached = "C:/User_Data/cover_cache/retry.jpg";
    let attempts = 0;
    mocks.invoke.mockImplementation(async cmd => cmd === "synth_characters"
      ? { roles: [{ ...role("retry"), cover: url, cover_exists: false }] }
      : cmd === "cover_resolve_many" ? { [url]: ++attempts === 1 ? "" : cached } : {});
    await act(async () => root.render(view(true)));
    const art = container.querySelector('[role="group"][aria-label="retry"] > div') as HTMLElement;
    await act(async () => { await vi.advanceTimersByTimeAsync(0); });
    expect(attempts).toBe(1);
    expect(art.style.backgroundImage).toBe("");
    await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
    expect(attempts).toBe(2);
    expect(art.style.backgroundImage).toContain(cached);
    expect(art.style.backgroundImage).not.toContain(url);
  });
  it("never requests or paints a rejected role cover", async () => {
    const url = "http://127.0.0.1:9881/private";
    mocks.invoke.mockImplementation(async cmd => cmd === "synth_characters"
      ? { roles: [{ ...role("rejected"), cover: url, cover_exists: false }] } : {});
    await act(async () => root.render(view(true)));
    const art = container.querySelector('[role="group"][aria-label="rejected"] > div') as HTMLElement;
    expect(art.style.backgroundImage).toBe("");
    const requested = mocks.invoke.mock.calls.filter(([cmd]) => cmd === "cover_resolve_many").flatMap(([, args]) => args?.urls ?? []);
    expect(requested).not.toContain(url);
  });
});
