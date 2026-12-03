// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// asset 协议在测试里按原样透传：要断言的正是「交给它的是哪条路径」。
vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (value: string) => value,
  invoke: vi.fn(),
}));

import { remoteCovers, roleCoverSrc } from "./cover";

const REMOTE = "https://api.turingmirror.com/v1/community/assets/ms-a-1/cover?v=abc";

beforeEach(() => {
  Object.assign(window, { __TAURI_INTERNALS__: {} });
});
afterEach(() => {
  delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
});

describe("roleCoverSrc", () => {
  it("shows the catalog cover of a community pack that has no local file", () => {
    // 社区包把封面留在清单里：cover 是远程地址，cover_exists 恒为 false。
    expect(roleCoverSrc({ cover: REMOTE, cover_exists: false, dir: "C:/User_Data/characters/x" })).toBe(REMOTE);
  });

  it("prefers the localised copy when the cover is cached", () => {
    const cache = { [REMOTE]: "C:/User_Data/cover_cache/1ca0c1221b36a43a9076149e.jpg" };
    expect(roleCoverSrc({ cover: REMOTE, cover_exists: false }, { cache })).toBe(cache[REMOTE]);
  });

  it("keeps the package file cover working", () => {
    expect(roleCoverSrc({ cover: "cover.jpg", cover_exists: true, dir: "C:/roles/voice" }))
      .toBe("C:/roles/voice/cover.jpg");
  });

  it("falls back to the generated art when the package file is missing", () => {
    expect(roleCoverSrc({ cover: "cover.jpg", cover_exists: false, dir: "C:/roles/voice" })).toBe("");
    expect(roleCoverSrc({ cover: "", cover_exists: true, dir: "C:/roles/voice" })).toBe("");
    expect(roleCoverSrc(null)).toBe("");
  });

  it("only busts the browser cache for local files", () => {
    expect(roleCoverSrc({ cover: "cover.jpg", cover_exists: true, dir: "C:/roles/voice" }, { bust: 3 }))
      .toBe("C:/roles/voice/cover.jpg?v=3");
    // 缓存路径本身按 URL 内容寻址，改封面就是改地址，不需要版本号。
    expect(roleCoverSrc({ cover: REMOTE, cover_exists: false }, { bust: 3 })).toBe(REMOTE);
  });
});

describe("remoteCovers", () => {
  it("collects the http covers once and skips local ones", () => {
    expect(remoteCovers([
      { cover: REMOTE, cover_exists: false },
      { cover: REMOTE, cover_exists: false },
      { cover: "cover.jpg", cover_exists: true, dir: "C:/roles/a" },
      { cover: "", cover_exists: false },
      { cover: undefined },
      null,
    ])).toEqual([REMOTE]);
  });
});
