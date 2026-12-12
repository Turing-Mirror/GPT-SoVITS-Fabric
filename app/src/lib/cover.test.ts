// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// asset 协议在测试里按原样透传：要断言的正是「交给它的是哪条路径」。
vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (value: string) => value,
  invoke: vi.fn(),
}));

import { isAllowedRemoteCover, remoteCovers, roleCoverSrc, resolveCover } from "./cover";
import coverPolicy from "../../config/cover-policy.json";

const REMOTE = "https://api.turingmirror.com/v1/community/assets/ms-a-1/cover?v=abc";
const CACHED = "C:/User_Data/cover_cache/1ca0c1221b36a43a9076149e.jpg";

beforeEach(() => {
  Object.assign(window, { __TAURI_INTERNALS__: {} });
});
afterEach(() => {
  delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
});

describe("roleCoverSrc", () => {
  it("shows the catalog cover of a community pack that has no local file", () => {
    // 社区包把封面留在清单里：cover 是远程地址，cover_exists 恒为 false。
    expect(roleCoverSrc({ cover: REMOTE, cover_exists: false, dir: "C:/User_Data/characters/x" }, { cache: { [REMOTE]: CACHED } })).toBe(CACHED);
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
    expect(roleCoverSrc({ cover: REMOTE, cover_exists: false }, { bust: 3, cache: { [REMOTE]: CACHED } })).toBe(CACHED);
  });

  it("keeps generated art until the remote cover is cached, without a direct fallback", () => {
    const role = { cover: REMOTE, cover_exists: false };
    expect(roleCoverSrc(role)).toBe("");
    expect(roleCoverSrc(role, { cache: { [REMOTE]: "" } })).toBe("");
    expect(roleCoverSrc(role, { cache: { [REMOTE]: REMOTE } })).toBe("");
    // Store and community covers retain their existing direct fallback.
    expect(resolveCover(REMOTE, {})).toBe(REMOTE);
  });
});

describe("shared remote cover policy", () => {
  it.each(coverPolicy.allowedHosts)("allows the catalog HTTPS host %s", host => {
    const url = `https://${host}/cover.png`;
    expect(isAllowedRemoteCover(url)).toBe(true);
    expect(remoteCovers([{ cover: url }])).toEqual([url]);
    expect(roleCoverSrc({ cover: url }, { cache: { [url]: CACHED } })).toBe(CACHED);
  });

  it.each([
    "https://tracker.example/cover.png", "https://api.turingmirror.com.evil.test/x",
    "http://api.turingmirror.com/x", "https://localhost/x", "https://localhost.localdomain/x",
    "https://127.0.0.1/x", "https://127.2.3.4/x", "https://2130706433/x", "https://0x7f000001/x",
    "https://10.0.0.1/x", "https://172.16.0.1/x", "https://192.168.0.1/x", "https://169.254.1.1/x", "https://100.64.0.1/x",
    "https://[::1]/x", "https://[fc00::1]/x", "https://[fe80::1]/x", "https://8.8.8.8/x",
    "https://user:pass@api.turingmirror.com/x", "https://@api.turingmirror.com/x",
    "https://api.turingmirror.com@127.0.0.1/x", "https://api.turingmirror.com\\@tracker.example/x",
    "https://api.turingmirror.com\n.evil.test/x", "ftp://cnb.cool/x", "not a URL",
  ])("rejects %s before collecting or displaying even a cached cover", url => {
    expect(isAllowedRemoteCover(url)).toBe(false);
    expect(remoteCovers([{ cover: url }])).toEqual([]);
    expect(roleCoverSrc({ cover: url, cover_exists: false }, { cache: { [url]: CACHED } })).toBe("");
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
