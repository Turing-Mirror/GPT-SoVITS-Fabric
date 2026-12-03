import { useEffect, useRef, useState } from "react";
import { invoke } from "./invoke";
import { coverSrc } from "./voices";
import coverPolicy from "../../config/cover-policy.json";

/** Only catalog HTTPS hosts may be fetched for an installed role. */
export function isAllowedRemoteCover(value: string): boolean {
  const cover = value.trim();
  if (/[\u0000-\u001f\u007f\\]/.test(cover)) return false;
  try {
    const url = new URL(cover);
    const authority = cover.match(/^https:\/\/([^/?#]*)/i)?.[1];
    return url.protocol === "https:" && authority !== undefined && !authority.includes("@")
      && !url.username && !url.password && coverPolicy.allowedHosts.includes(url.hostname);
  } catch { return false; }
}

/**
 * 封面本地化：把远程封面 URL 交给 Rust 下载到 `User_Data/cover_cache/`
 * 并返回本地缓存路径（asset 协议可显示）。一次成功永久可用 —— 以前每次
 * 打开商店都全量重拉 CNB 远程图，国内访问间歇失败就随机缺封面。
 *
 * 返回 url → 本地路径的映射；失败的条目是空串，渲染时回退远程直连。
 */
export function useCoverCache(urls: string[]): Record<string, string> {
  const [map, setMap] = useState<Record<string, string>>({});
  const resolved = useRef<Record<string, string>>({});
  // urls 每次渲染都是新引用，拿内容当依赖：内容没变就不重拉。
  const key = urls.join(" ");
  useEffect(() => {
    let alive = true;
    const http = [...new Set(urls.filter(u => /^https?:\/\//i.test(u) && !resolved.current[u]))];
    if (!http.length) return;
    const timers: number[] = [];
    // 国内访问封面源间歇失败，单次全量解析总有几个 URL 掉队。失败的 URL
    // 隔 2 秒再拉一次（共 5 次尝试，覆盖几秒的网络抖动），成功即补上 ——
    // 图片「晚点出现」而不是本次会话一直缺。已成功的走磁盘缓存，重试开销很小。
    const run = (list: string[], delay: number, retries: number) => {
      if (!list.length || retries < 0) return;
      timers.push(
        window.setTimeout(() => {
          if (!alive) return;
          try {
            invoke<Record<string, string>>("cover_resolve_many", { urls: list })
              .then((m) => {
                if (!alive || !m) return;
                const found = Object.fromEntries(Object.entries(m).filter(([url, path]) => path && !resolved.current[url]));
                if (Object.keys(found).length > 0) {
                  Object.assign(resolved.current, found);
                  setMap(prev => ({ ...prev, ...found }));
                }
                if (retries > 0) run(list.filter((u) => !m[u]), 2000, retries - 1);
              })
              .catch(() => run(list, 2000, retries - 1));
          } catch {
            /* 浏览器预览没有 Tauri 后端 */
          }
        }, delay),
      );
    };
    run(http, 0, 4);
    return () => {
      alive = false;
      timers.forEach((t) => clearTimeout(t));
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);
  return map;
}

/** 渲染时查表：远程 URL 有本地缓存用本地（asset 协议），否则原样远程直连。 */
export function resolveCover(url: string | undefined, map: Record<string, string>): string {
  if (!url) return "";
  if (!/^https?:\/\//i.test(url)) return coverSrc(url);
  const p = map[url];
  return p ? coverSrc(p) : coverSrc(url);
}

/** 角色卡片画封面要用到的三样：包内文件名（或远程地址）、它是否存在、包目录。 */
export type RoleCover = { cover?: string; cover_exists?: boolean; dir?: string };

/**
 * 角色卡片的封面地址 —— 本地文件走 asset 协议，远程地址走封面缓存。
 *
 * 只认 `cover_exists` 是不够的：社区/第三方角色包的封面只存在清单里（上传时
 * 走的是 `coverUploadId`，包里没有 `cover.jpg`），`store::install_voice_pack_zip`
 * 把清单的 `cover_url` 原样写进 `config.json` 的 `cover`。于是这类角色的
 * `cover_exists` 恒为 false（`synth::list_characters` 判的是包内文件），
 * 卡片就永远只剩 `artOf()` 画出来的底色。
 */
export function roleCoverSrc(
  role: RoleCover | null | undefined,
  opts: { cache?: Record<string, string>; bust?: number | string } = {},
): string {
  const cover = (role?.cover ?? "").trim();
  if (!cover) return "";
  if (/^https?:/i.test(cover)) {
    if (!isAllowedRemoteCover(cover)) return "";
    const cached = opts.cache?.[cover];
    // Failed/missing cache entries keep generated art; never load a role URL directly.
    return cached && !/^https?:/i.test(cached) ? coverSrc(cached) : "";
  }
  if (!role?.cover_exists || !role?.dir) return "";
  const src = coverSrc(`${role.dir.replace(/[\\/]+$/, "")}/${cover}`);
  return src && opts.bust !== undefined ? `${src}?v=${opts.bust}` : src;
}

/** 列表里需要本地化缓存的远程封面（交给 `useCoverCache`）。 */
export function remoteCovers(roles: (RoleCover | null | undefined)[]): string[] {
  const urls = roles.map((role) => (role?.cover ?? "").trim()).filter(isAllowedRemoteCover);
  return [...new Set(urls)];
}
