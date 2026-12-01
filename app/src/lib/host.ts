import { convertFileSrc } from "@tauri-apps/api/core";
import { lanPick } from "./lanPick";

/**
 * 界面运行在哪里：桌面软件（Tauri 或其他宿主注入的同名桥）还是局域网浏览器。
 *
 * 局域网模式下，命令走 `/lan/rpc`，事件走 `/lan/events`，文件走 `/lan/file`，
 * 接口约定见 docs/codex/lan-web-backend.md。界面其余代码不必关心差别。
 */

export type HostMode = "desktop" | "lan" | "preview";

/** 开发时把 VITE_LAN 设为 1，并让 Vite 把 /lan 代理到主程序，即可按局域网模式调试。 */
export function hostMode(): HostMode {
  if (typeof window === "undefined") return "preview";
  if ("__TAURI_INTERNALS__" in window) return "desktop";
  if (import.meta.env.PROD || import.meta.env.VITE_LAN === "1") return "lan";
  return "preview";
}

export const isLan = () => hostMode() === "lan";
/** 桌面软件本身（窗口、托盘、本机文件对话框都可用）。 */
export const isDesktop = () => hostMode() === "desktop";
/** 有后台可调用：桌面软件或局域网浏览器。浏览器预览没有。 */
export const hasBackend = () => hostMode() !== "preview";

export type LanControl = {
  holder: null | { id: string; name: string; local: boolean };
  mine: boolean;
  lease?: string;
  generation: number;
  expiresAt?: number;
};

export type LanSession = {
  device: { id: string; name: string };
  csrf: string;
  instance: string;
  bootId: string;
  control: LanControl;
};

export class LanError extends Error {
  constructor(readonly code: string, message?: string, readonly diagnostic?: unknown) {
    super(message || code);
    this.name = "LanError";
  }
}

let session: LanSession | null = null;
const sessionListeners = new Set<(s: LanSession | null) => void>();

export function lanSession() {
  return session;
}

export function onLanSession(fn: (s: LanSession | null) => void) {
  sessionListeners.add(fn);
  return () => { sessionListeners.delete(fn); };
}

function setSession(next: LanSession | null) {
  session = next;
  for (const fn of sessionListeners) fn(next);
}

async function readError(res: Response): Promise<LanError> {
  try {
    const body = await res.json() as { error?: { code?: string; message?: string; diagnostic?: unknown } };
    return new LanError(body.error?.code || `http_${res.status}`, body.error?.message, body.error?.diagnostic);
  } catch {
    return new LanError(`http_${res.status}`);
  }
}

/** 取当前会话。未配对返回 null。 */
export async function loadSession(): Promise<LanSession | null> {
  const res = await fetch("/lan/session", { credentials: "same-origin", cache: "no-store" });
  if (res.status === 401) {
    setSession(null);
    return null;
  }
  if (!res.ok) throw await readError(res);
  const next = await res.json() as LanSession;
  setSession(next);
  return next;
}

/** 用二维码里的票据或六位码配对，成功后取会话。 */
export async function pair(input: { ticket: string } | { code: string }, name: string): Promise<LanSession> {
  const res = await fetch("/lan/pair", {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ ...input, name }),
  });
  if (!res.ok) throw await readError(res);
  const next = await loadSession();
  if (!next) throw new LanError("unauthorized");
  return next;
}

async function post<T>(path: string, body: unknown, headers: Record<string, string> = {}): Promise<T> {
  const csrf = session?.csrf ?? "";
  const res = await fetch(path, {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json", "X-TRM-CSRF": csrf, ...headers },
    body: JSON.stringify(body),
  });
  if (res.status === 401) {
    setSession(null);
    throw new LanError("unauthorized");
  }
  if (!res.ok) throw await readError(res);
  return await res.json() as T;
}

/** 申请、续租、释放控制权。 */
export async function control(action: "acquire" | "renew" | "release", takeover = false): Promise<LanControl> {
  const next = await post<LanControl>("/lan/control", { action, takeover, lease: session?.control.lease });
  if (session) setSession({ ...session, control: next });
  return next;
}

/** 收到推送的控制权变化时更新会话。 */
export function applyControl(next: LanControl) {
  if (session) setSession({ ...session, control: next });
}

let counter = 0;
function requestId() {
  counter += 1;
  return `${Date.now().toString(36)}-${counter.toString(36)}-${randomHex(6)}`;
}

/** 浏览器在局域网 HTTP 下没有 crypto.randomUUID，只用 getRandomValues。 */
export function randomHex(bytes: number) {
  const buf = new Uint8Array(bytes);
  crypto.getRandomValues(buf);
  return Array.from(buf, (b) => b.toString(16).padStart(2, "0")).join("");
}

async function rpc<T>(cmd: string, args: unknown, id = requestId()): Promise<T> {
  const body = await post<{ ok: true; result: T } | { ok: false; error: { code: string; message?: string; diagnostic?: unknown } }>(
    "/lan/rpc",
    { cmd, args: args ?? {}, requestId: id },
  );
  if (body.ok) return body.result;
  throw new LanError(body.error.code, body.error.message, body.error.diagnostic);
}

/** 网页端只能改合成设置；其余设置项（语言、引导、显卡等）属于电脑本机。 */
const LAN_CONFIG_PREFIX = "synth_";
/** 本页提交、尚未结束的合成；取消时按各自的请求编号逐个取消。 */
const synthRequests = new Set<string>();

/** 局域网模式下调用后台命令。桌面命令与局域网命令不同的几处在这里对应。 */
export async function lanInvoke<T>(cmd: string, args?: unknown): Promise<T> {
  const a = (args ?? {}) as Record<string, unknown>;
  switch (cmd) {
    case "config_set": {
      const patch = Object.fromEntries(
        Object.entries((a.patch ?? {}) as Record<string, unknown>).filter(([k]) => k.startsWith(LAN_CONFIG_PREFIX)),
      );
      if (!Object.keys(patch).length) {
        return { config: await rpc("config_get", {}), hot: {}, needs_restart: [] } as T;
      }
      return rpc<T>("lan_config_set", { ...a, patch });
    }
    case "role_delete":
      // 界面在调用前已弹出确认框。
      return rpc<T>(cmd, { ...a, confirmed: true });
    case "synth_start": {
      const id = requestId();
      synthRequests.add(id);
      try {
        return await rpc<T>(cmd, a, id);
      } finally {
        synthRequests.delete(id);
      }
    }
    case "synth_cancel":
      await Promise.all([...synthRequests].map((id) => rpc("lan_synth_cancel", { id }).catch(() => undefined)));
      return null as T;
    default: {
      const picked = await lanPick<T>(cmd, a, rpc);
      return picked === undefined ? rpc<T>(cmd, a) : picked;
    }
  }
}

/** 本机文件（局域网模式下是资源令牌路径）转成界面能加载的地址。 */
export function fileSrc(path: string) {
  const mode = hostMode();
  if (mode === "desktop") return convertFileSrc(path);
  if (mode === "lan") return lanFileUrl(path);
  return path;
}

/** 资源令牌路径转成局域网文件地址。 */
export function lanFileUrl(path: string) {
  return `/lan/file/${path.split("/").map(encodeURIComponent).join("/")}`;
}

export function lanDownloadUrl(path: string) {
  return `/lan/download/${path.split("/").map(encodeURIComponent).join("/")}`;
}

/** 上传一个文件，返回可直接作为命令参数的路径。 */
export async function lanUpload(file: Blob, name: string, onProgress?: (done: number, total: number) => void): Promise<string> {
  const csrf = session?.csrf ?? "";
  const result = await new Promise<{ path: string }>((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open("POST", "/lan/upload");
    xhr.withCredentials = true;
    xhr.setRequestHeader("X-TRM-CSRF", csrf);
    xhr.setRequestHeader("X-TRM-Filename", encodeURIComponent(name));
    xhr.responseType = "json";
    xhr.upload.onprogress = (e) => { if (e.lengthComputable) onProgress?.(e.loaded, e.total); };
    xhr.onload = () => {
      const body = xhr.response as { path?: string; error?: { code?: string; message?: string } } | null;
      if (xhr.status >= 200 && xhr.status < 300 && body?.path) resolve({ path: body.path });
      else reject(new LanError(body?.error?.code || `http_${xhr.status}`, body?.error?.message));
    };
    xhr.onerror = () => reject(new LanError("network"));
    xhr.send(file);
  });
  return result.path;
}

/**
 * 局域网 HTTP 页面不是安全上下文：没有 crypto.randomUUID，也没有异步剪贴板。
 * 启动时补上，界面里现有的调用不用改。
 */
export function installLanPolyfills() {
  const c = globalThis.crypto as Crypto & { randomUUID?: () => string };
  if (c && typeof c.randomUUID !== "function") {
    Object.defineProperty(c, "randomUUID", {
      configurable: true,
      value: () => {
        const b = new Uint8Array(16);
        c.getRandomValues(b);
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        const h = Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
        return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
      },
    });
  }
  if (typeof navigator !== "undefined" && !navigator.clipboard) {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: async (text: string) => {
          const area = document.createElement("textarea");
          area.value = text;
          area.setAttribute("readonly", "");
          area.style.position = "fixed";
          area.style.opacity = "0";
          document.body.appendChild(area);
          area.select();
          const ok = document.execCommand("copy");
          area.remove();
          if (!ok) throw new Error("clipboard_unavailable");
        },
      },
    });
  }
}
