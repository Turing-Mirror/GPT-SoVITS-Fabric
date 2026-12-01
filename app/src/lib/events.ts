/**
 * 后台事件。桌面软件里就是 Tauri 的 listen；局域网浏览器里所有监听共用一条
 * `/lan/events` WebSocket，断开后自动重连。
 */
import { listen as tauriListen, type EventCallback, type UnlistenFn } from "@tauri-apps/api/event";
import { applyControl, isLan, loadSession, type LanControl } from "./host";

export type { EventCallback, UnlistenFn };

/** 局域网连接状态变化时发出的本地事件。载荷为 LanLink。 */
export const LAN_LINK_EVENT = "lan://link";
export type LanLink = { state: "connecting" | "open" | "closed" | "stopping"; restarted?: boolean };

type Handler = (event: { event: string; id: number; payload: unknown }) => void;

const handlers = new Map<string, Set<Handler>>();
let socket: WebSocket | null = null;
let retry = 0;
let timer = 0;
let bootId: string | null = null;
let stopping = false;

/** 重连间隔：0.5 秒起，每次翻倍，最多 8 秒。 */
const RETRY_MIN_MS = 500;
const RETRY_MAX_MS = 8000;

function dispatch(event: string, payload: unknown, id = 0) {
  const set = handlers.get(event);
  if (!set) return;
  for (const fn of [...set]) {
    try {
      fn({ event, id, payload });
    } catch (error) {
      console.error(error);
    }
  }
}

function link(state: LanLink["state"], restarted?: boolean) {
  dispatch(LAN_LINK_EVENT, { state, restarted } satisfies LanLink);
}

function connect() {
  if (socket || typeof WebSocket === "undefined") return;
  const url = new URL("/lan/events", location.href);
  url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
  link("connecting");
  const ws = new WebSocket(url);
  socket = ws;
  ws.onopen = () => {
    retry = 0;
    stopping = false;
    link("open");
  };
  ws.onmessage = (msg) => {
    let data: { event?: string; payload?: unknown; seq?: number; bootId?: string };
    try {
      data = JSON.parse(String(msg.data));
    } catch {
      return;
    }
    if (!data.event) return;
    if (data.bootId) {
      // 主程序重启过：重新取会话（控制权会丢），通知页面刷新状态。
      if (bootId && data.bootId !== bootId) {
        void loadSession().catch(() => undefined);
        link("open", true);
      }
      bootId = data.bootId;
    }
    if (data.event === "control.changed") applyControl(data.payload as LanControl);
    if (data.event === "server.stopping") {
      stopping = true;
      link("stopping");
    }
    dispatch(data.event, data.payload, data.seq ?? 0);
  };
  ws.onclose = () => {
    socket = null;
    if (!stopping) link("closed");
    if (!anyListener()) return;
    const wait = Math.min(RETRY_MAX_MS, RETRY_MIN_MS * 2 ** retry);
    retry += 1;
    window.clearTimeout(timer);
    timer = window.setTimeout(connect, wait);
  };
}

function anyListener() {
  for (const set of handlers.values()) if (set.size) return true;
  return false;
}

/** 与 @tauri-apps/api/event 的 listen 用法相同。 */
export async function listen<T>(event: string, handler: EventCallback<T>): Promise<UnlistenFn> {
  if (!isLan()) return tauriListen<T>(event, handler);
  const fn = handler as unknown as Handler;
  let set = handlers.get(event);
  if (!set) handlers.set(event, (set = new Set()));
  set.add(fn);
  connect();
  return () => {
    handlers.get(event)?.delete(fn);
  };
}

/** 页面主动重连（例如用户点「重新连接」）。 */
export function reconnectLan() {
  retry = 0;
  window.clearTimeout(timer);
  connect();
}
