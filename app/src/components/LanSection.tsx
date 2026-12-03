import { useCallback, useEffect, useState } from "react";
import { invoke } from "../lib/invoke";
import { Block, Btn, Group, ListItem, Select, Toggle } from "../trm";
import { t } from "../i18n/t";

/**
 * 「其他」页的局域网访问：同一局域网的手机或电脑用浏览器打开本机界面。
 *
 * 开关和网卡决定监听哪个地址；「添加设备」生成两分钟有效的二维码和六位码；
 * 已配对设备可以撤销；有设备在操作时，本机可以收回控制权。
 */

type Address = { address: string; name: string };
type Status = { enabled: boolean; address: string; port: number; addresses: Address[]; url?: string; error?: string;
  tls?: { fingerprint: { hex: string; base64: string }; certificateSha256: string } };
type Invite = { url: string; qr: string; code: string; expiresAt: number };
type Device = { id: string; name: string; online: boolean };
type Control = { holder: { id: string; name: string; local: boolean } | null };

const POLL_MS = 3000;

/** 优先选常见的家用网段，避开虚拟网卡和回环地址。 */
function preferredAddress(list: Address[]): string {
  const v4 = list.filter((a) => /^\d+\.\d+\.\d+\.\d+$/.test(a.address) && !a.address.startsWith("127."));
  const home = v4.find((a) => /^(192\.168|10)\./.test(a.address)) ?? v4.find((a) => /^172\.(1[6-9]|2\d|3[01])\./.test(a.address));
  return (home ?? v4[0] ?? list[0])?.address ?? "";
}

function errorText(e: unknown): string {
  const s = String((e as { message?: string })?.message ?? e);
  if (s.includes("invalid_address")) return t("lanAccess.errAddress");
  if (s.includes("frontend_missing")) return t("lanAccess.errFrontend");
  if (s.includes("server_stopped")) return t("lanAccess.errStopped");
  return t("lanAccess.errStart");
}

export function LanSection() {
  const [status, setStatus] = useState<Status | null>(null);
  const [devices, setDevices] = useState<Device[]>([]);
  const [control, setControl] = useState<Control | null>(null);
  const [invite, setInvite] = useState<Invite | null>(null);
  const [now, setNow] = useState(Date.now());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const refresh = useCallback(async () => {
    const s = await invoke<Status>("lan_status").catch(() => null);
    setStatus(s);
    if (!s?.enabled) return;
    setDevices(await invoke<Device[]>("lan_devices").catch(() => []));
    setControl(await invoke<Control>("lan_control").catch(() => null));
  }, []);

  useEffect(() => {
    void refresh();
    const id = window.setInterval(() => void refresh(), POLL_MS);
    return () => window.clearInterval(id);
  }, [refresh]);

  // 邀请倒计时：到期后隐藏二维码
  useEffect(() => {
    if (!invite) return;
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [invite]);
  const left = invite ? Math.max(0, Math.ceil((invite.expiresAt - now) / 1000)) : 0;

  const run = async (task: () => Promise<unknown>) => {
    setBusy(true);
    setError("");
    try {
      await task();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
      void refresh();
    }
  };

  const apply = (enabled: boolean, address?: string) =>
    run(async () => {
      const addr = address ?? (status?.address || preferredAddress(status?.addresses ?? []));
      setStatus(await invoke<Status>("lan_set", { enabled, address: addr }));
      if (!enabled) setInvite(null);
    });

  const addDevice = () =>
    run(async () => {
      setInvite(await invoke<Invite>("lan_invite"));
      setNow(Date.now());
    });

  const enabled = !!status?.enabled;
  const addressOptions = (status?.addresses ?? []).map((a) => ({ id: a.address, label: t("s.labelWithDetail", { v0: a.address, v1: a.name }) }));
  const holder = control?.holder && !control.holder.local ? control.holder : null;

  return (
    <Block id="more-lan" title={t("lanAccess.title")}>
      <Group>
        <ListItem
          title={t("lanAccess.title")}
          desc={error || status?.error || (enabled ? status?.url : undefined)}
          right={
            <Toggle
              look="compact"
              label={enabled ? t("lanAccess.on") : t("lanAccess.off")}
              checked={enabled}
              disabled={!status || busy}
              onChange={(v) => void apply(v)}
            />
          }
        />
        <ListItem
          title={t("lanAccess.address")}
          right={
            <Select
              value={status?.address || preferredAddress(status?.addresses ?? [])}
              options={addressOptions}
              disabled={!status || busy || !addressOptions.length}
              ariaLabel={t("lanAccess.address")}
              onChange={(v) => void apply(enabled, v)}
            />
          }
        />
        {enabled ? (
          <ListItem title={t("s.lanTlsTrustTitle")} desc={t("s.lanTlsTrustHint")}
            right={<Btn disabled={busy} onClick={() => void run(() => invoke("lan_export_ca"))}>{t("s.lanExportCa")}</Btn>} />
        ) : null}
        {enabled && status?.tls ? (
          <div className="px-5 py-3 break-all text-[12.5px] text-[var(--meta)]">
            <p>{t("s.lanCaFingerprint", { fingerprint: status.tls.certificateSha256 })}</p>
            <p>{t("s.lanSpkiFingerprint", { fingerprint: status.tls.fingerprint.base64 })}</p>
          </div>
        ) : null}
        {enabled ? (
          <ListItem
            title={t("lanAccess.add")}
            desc={t("lanAccess.addDesc")}
            right={<Btn busy={busy} onClick={() => void addDevice()}>{t(invite && left > 0 ? "lanAccess.refresh" : "lanAccess.add")}</Btn>}
          />
        ) : null}
        {enabled && invite ? (
          <div className="px-5 py-4 flex flex-wrap gap-6 items-center">
            {left > 0 && invite.qr ? (
              <img
                src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(invite.qr)}`}
                alt={t("lanAccess.add")}
                draggable={false}
                className="w-48 h-48 bg-white rounded-[var(--rs)] select-none"
              />
            ) : null}
            <div className="flex flex-col gap-2 min-w-0 flex-1 text-[13px]">
              {left > 0 ? (
                <>
                  <span className="text-[var(--meta)]">{t("lanAccess.code")}</span>
                  <span className="text-[22px] font-semibold tracking-[0.2em] tabular-nums">{invite.code}</span>
                  <span className="break-all">{status?.url}</span>
                  <span className="text-[12.5px] text-[var(--meta)]">{t("lanAccess.expires", { n: left })}</span>
                </>
              ) : (
                <span role="status" className="text-[var(--meta)]">{t("lanAccess.expired")}</span>
              )}
            </div>
          </div>
        ) : null}
        {enabled && holder ? (
          <ListItem
            title={t("lanAccess.control")}
            desc={t("lan.heldBy", { name: holder.name })}
            right={<Btn busy={busy} onClick={() => void run(() => invoke("lan_control_take"))}>{t("lanAccess.takeBack")}</Btn>}
          />
        ) : null}
        {enabled
          ? devices.map((d) => (
              <ListItem
                key={d.id}
                title={d.name}
                desc={d.online ? t("lanAccess.online") : t("lanAccess.offline")}
                right={<Btn disabled={busy} onClick={() => void run(() => invoke("lan_revoke", { id: d.id }))}>{t("lanAccess.revoke")}</Btn>}
              />
            ))
          : null}
      </Group>
    </Block>
  );
}
