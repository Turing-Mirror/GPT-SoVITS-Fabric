/**
 * 局域网浏览器的入口：未配对时显示配对界面；配对后显示界面本体，顶部一条控制权状态。
 *
 * 二维码打开的地址带 `#pair=<票据>`，读到后立即从地址栏移除再兑换。没有摄像头的电脑
 * 输入电脑上显示的六位验证码。控制权同一时间只有一台设备持有，查看状态下可以一键接管。
 */
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Btn, CenterPanel, TextInput, useI18n } from "../trm";
import { control, installLanPolyfills, LanError, lanSession, loadSession, onLanSession, pair, type LanSession } from "../lib/host";
import { LAN_LINK_EVENT, listen, reconnectLan, type LanLink } from "../lib/events";

/** 持有控制权时的续租间隔，与后台 30 秒租约相配。 */
const RENEW_MS = 10_000;
const CODE_LENGTH = 6;

export function LanGate({ children }: { children: ReactNode }) {
  const { t } = useI18n();
  const [state, setState] = useState<"loading" | "pair" | "ready">("loading");
  const [error, setError] = useState("");

  useEffect(() => {
    installLanPolyfills();
    const match = /[#&]pair=([0-9a-fA-F]{16,128})/.exec(location.hash);
    if (match) {
      history.replaceState(null, "", location.pathname + location.search);
      pair({ ticket: match[1] }, t("lan.deviceName"))
        .then(() => setState("ready"))
        .catch((e) => {
          setError(errorKey(e));
          setState("pair");
        });
      return;
    }
    loadSession()
      .then((s) => setState(s ? "ready" : "pair"))
      .catch((e) => {
        setError(errorKey(e));
        setState("pair");
      });
    // 只在启动时判断一次；之后会话失效由 onLanSession 处理。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => onLanSession((s) => { if (!s) setState("pair"); }), []);

  if (state === "loading") return null;
  if (state === "pair") return <PairScreen error={error} onPaired={() => { setError(""); setState("ready"); }} />;
  return (
    <div className="h-full flex flex-col min-h-0 overflow-hidden">
      <ControlBar />
      <div className="flex-1 min-h-0">{children}</div>
    </div>
  );
}

/** 只记文案键，渲染时再翻译，语言包晚到也不会显示成别的语言。 */
function errorKey(e: unknown) {
  if (e instanceof LanError && e.code === "invalid_invite") return "lan.invalid";
  if (e instanceof LanError && e.code === "rate_limited") return "lan.rateLimited";
  return "lan.failed";
}

function PairScreen({ error, onPaired }: { error: string; onPaired: () => void }) {
  const { t } = useI18n();
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(error);
  useEffect(() => setFailed(error), [error]);

  const submit = async () => {
    if (code.length !== CODE_LENGTH || busy) return;
    setBusy(true);
    setFailed("");
    try {
      await pair({ code }, t("lan.deviceName"));
      onPaired();
    } catch (e) {
      setFailed(errorKey(e));
      setCode("");
    } finally {
      setBusy(false);
    }
  };

  return (
    <CenterPanel
      title={t("lan.pairTitle")}
      sub={t("lan.pairHint")}
      foot={<Btn primary busy={busy} disabled={code.length !== CODE_LENGTH} onClick={() => void submit()}>{t("lan.connect")}</Btn>}
    >
      <form onSubmit={(e) => { e.preventDefault(); void submit(); }}>
        <TextInput
          value={code}
          onChange={(v) => setCode(v.replace(/\D/g, "").slice(0, CODE_LENGTH))}
          aria-label={t("lan.code")}
          placeholder={t("lan.code")}
          inputMode="numeric"
          autoComplete="one-time-code"
          autoFocus
          invalid={Boolean(failed)}
        />
      </form>
      {failed ? <p role="alert" className="lan-error">{t(failed)}</p> : null}
    </CenterPanel>
  );
}

/** 顶部状态条：仅查看时显示谁在操作并可接管；连接断开时可重新连接。持有控制权时不显示。 */
function ControlBar() {
  const { t } = useI18n();
  const [session, setSession] = useState<LanSession | null>(lanSession());
  const [link, setLink] = useState<LanLink["state"]>("connecting");
  const [busy, setBusy] = useState(false);
  const renewing = useRef(0);

  useEffect(() => onLanSession(setSession), []);
  useEffect(() => {
    const off = listen<LanLink>(LAN_LINK_EVENT, (e) => setLink(e.payload.state));
    return () => { void off.then((fn) => fn()); };
  }, []);

  const mine = Boolean(session?.control.mine);
  useEffect(() => {
    if (!mine) return;
    renewing.current = window.setInterval(() => { void control("renew").catch(() => undefined); }, RENEW_MS);
    return () => window.clearInterval(renewing.current);
  }, [mine]);

  if (link === "closed" || link === "stopping") {
    return (
      <div className="lan-bar" role="status">
        <span>{t(link === "stopping" ? "lan.stopping" : "lan.offline")}</span>
        <Btn onClick={() => reconnectLan()}>{t("lan.reconnect")}</Btn>
      </div>
    );
  }
  if (!session || mine) return null;
  const holder = session.control.holder;
  const take = async () => {
    setBusy(true);
    try {
      await control("acquire", Boolean(holder));
    } catch {
      // 失败时状态条保持原样；推送会带来最新的控制权。
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="lan-bar" role="status">
      <span>{holder ? t("lan.heldBy", { name: holder.local ? t("lan.thisComputer") : holder.name }) : t("lan.viewing")}</span>
      <Btn primary busy={busy} onClick={() => void take()}>{t(holder ? "lan.takeOver" : "lan.take")}</Btn>
    </div>
  );
}
