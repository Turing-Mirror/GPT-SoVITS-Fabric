import { readDiagnostic } from "../lib/diagnostics";
import { useErrorNoticeEffect } from "../components/ErrorNote";
import { createContext, useContext, useEffect, useMemo, useState, memo, type ComponentProps, type ReactNode } from "react";
import { Filters, SearchBox, Switch, TextInput } from "trm-ui";
import { invoke } from "../lib/invoke";
import { CatalogTransition } from "../components/CatalogTransition";
import { Block, Btn, Group, ListItem, PageHead, PagePad, Warn } from "../components/ui";
import { openExternal } from "../lib/external";
import { CREDITS } from "../lib/credits";
import { Field, Select, Slider } from "../components/controls";
import { useConfig } from "../hooks/useConfig";
import { tips } from "../lib/config";
import type { EngineStatus } from "../lib/engine";
import { t, LOCALES, useI18n, type LocaleCode } from "../i18n";
import { useLanLayout } from "../lib/layout";

const TAB_KEYS = [
  "appearance",
  "general",
  "update",
  "credits",
] as const;

export type SettingsTab = (typeof TAB_KEYS)[number];
type TabKey = SettingsTab;

async function pickWallpaper(
  set: (key: string, value: unknown, immediate?: boolean) => void,
) {
  try {
    const p = await invoke<string | null>("pick_wallpaper");
    if (p) set("wallpaper_path", p, true);
  } catch {
    /* cancelled */
  }
}

async function safeInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T | null> {
  try {
    return await invoke<T>(cmd, args);
  } catch {
    // 浏览器预览 / 引擎未就绪时静默：设置页不能因为一个探测失败整页崩。
    return null;
  }
}

type Props = {
  status?: EngineStatus;
  onReloadDevices?: () => void;
  /** True while the worker is re-enumerating. */
  devicesBusy?: boolean;
  /** False until the worker finishes its cold start, which is when device
   *  names first exist. Drives the empty-state line below. */
  workerAlive?: boolean;
  onCheckUpdate?: () => void;
  updateLine?: string;
  updateBusy?: boolean;
  /** 跳到说明页。 */
  onOpenHelp?: () => void;
  /** 跳到「其他」页的仓库与社媒。说明页解决不了的，只能找人。 */
  onOpenCommunity?: () => void;
  /** 跨主页面导航保留当前设置子页；不传则保持组件自身的默认状态。 */
  selectedTab?: SettingsTab;
  onTabChange?: (tab: SettingsTab) => void;
};

const CARD =
  "bg-[var(--group)] rounded-[var(--r)] px-5 py-[22px] flex flex-col gap-6";

/** 设置页搜索词（已转小写）。空串表示没在搜索。 */
const SettingsQuery = createContext("");

/** 搜索时，只在给出的文字里有搜索词才显示。 */
function Searchable({ text, children }: { text: (string | undefined)[]; children: ReactNode }) {
  const needle = useContext(SettingsQuery);
  if (needle && !text.some((value) => value?.toLowerCase().includes(needle))) return null;
  return <div data-setting className="flex flex-col gap-6">{children}</div>;
}

/** 一个设置项。搜索时只留标题或说明里有搜索词的项。 */
function Setting(props: ComponentProps<typeof Field>) {
  return <Searchable text={[props.label, props.tip, props.desc]}><Field {...props} /></Searchable>;
}

/** 开关类设置项：标题在左，开关在右，说明放进问号。 */
function SwitchSetting({ label, tip, desc, checked, onChange, disabled }: {
  label: string;
  tip?: string;
  desc?: string;
  checked: boolean;
  onChange: (value: boolean) => void;
  disabled?: boolean;
}) {
  return <Setting label={label} tip={tip} desc={desc} inline
    control={<Switch checked={checked} onChange={onChange} label={label} disabled={disabled} />} />;
}

/** 一个设置卡片。搜索时若卡内无命中项则隐藏，避免多卡分类出现空卡片。 */
function SettingCard({ className = "", children }: { className?: string; children: ReactNode }) {
  const needle = useContext(SettingsQuery);
  return (
    <div className={`${CARD} ${needle ? "hidden has-[[data-setting]]:flex" : ""} ${className}`}>
      {children}
    </div>
  );
}

/** 一个分类。搜索词命中分类名时整类显示；否则只在有命中的项时显示。 */
function Section({ label, needle, children }: { label: string; needle: string; children: ReactNode }) {
  const own = needle && !label.toLowerCase().includes(needle) ? needle : "";
  return (
    <SettingsQuery.Provider value={own}>
      <div className={own ? "hidden has-[[data-setting]]:block" : undefined}>{children}</div>
    </SettingsQuery.Provider>
  );
}

/** 致谢：每组一块，名称旁给打开主页的按钮。 */
function Credits() {
  return (
    <>
      {CREDITS.map((group) => (
        <Searchable key={group.titleKey} text={[t(group.titleKey), ...group.items.map((item) => item.name)]}>
          <Block title={t(group.titleKey)} className="!mt-6">
            <Group>
              {group.items.map((item) => (
                <ListItem
                  key={item.name}
                  title={item.name}
                  right={<Btn onClick={() => void openExternal(item.url)}>{t("s.65fc81e161")}</Btn>}
                />
              ))}
            </Group>
          </Block>
        </Searchable>
      ))}
    </>
  );
}

function SettingsPageImpl({
  onCheckUpdate,
  updateLine,
  updateBusy = false,
  onOpenCommunity,
  selectedTab,
  onTabChange,
}: Props = {}) {
  const { t, locale, setLocale } = useI18n();
  const layout = useLanLayout();
  // Must re-resolve on locale change — module-level t() freezes zh-CN at import.
  // eslint-disable-next-line react-hooks/exhaustive-deps -- tips() 读全局语言，locale 是重算信号
  const TIPS = useMemo(() => tips(), [locale]);
  const tabLabels = useMemo(
    () =>
      Object.fromEntries(
        TAB_KEYS.map((k) => [k, t(`settings.tabs.${k}`)]),
      ) as Record<TabKey, string>,
    [t],
  );
  const [localTab, setLocalTab] = useState<TabKey>("appearance");
  const [query, setQuery] = useState("");
  const needle = query.trim().toLowerCase();
  const tab = selectedTab ?? localTab;
  const setTab = (next: TabKey) => {
    setLocalTab(next);
    onTabChange?.(next);
  };
  // 搜索时各分类一起列出命中的项；没在搜索时只显示当前分类。
  const shown = (k: TabKey) => Boolean(needle) || tab === k;
  const c = useConfig();
  // 开机自启：状态以注册表为准（autostart_get），不进 app_config。
  const [autoStart, setAutoStart] = useState(false);
  const [autoStartBusy, setAutoStartBusy] = useState(false);
  /** 上一次注册的结果。被别的软件占掉的组合要说出来，不然用户只会觉得没生效。 */
  const [hotkeyFailed, setHotkeyFailed] = useState<string[]>([]);
  const applyHotkeys = async (enabled: boolean) => {
    const r = await safeInvoke<{ failed?: string[] }>("hotkeys_apply", { enabled });
    setHotkeyFailed(r?.failed ?? []);
  };
  const hotkeyNote = hotkeyFailed.length
    ? t("settings.hotkeyTaken", { v0: hotkeyFailed.join(", ") })
    : undefined;
  useEffect(() => {
    let alive = true;
    void safeInvoke<{ enabled: boolean }>("autostart_get").then((s) => {
      if (alive && s) setAutoStart(s.enabled);
    });
    return () => {
      alive = false;
    };
  }, []);
  // 「在线更新」里那行当前版本。和「其他」页读的是同一个命令，也就是同一个
  // APP_VERSION —— 两处显示不一致的话，一定是有人又手写了版本号。
  const [appVersion, setAppVersion] = useState("");
  useEffect(() => {
    let alive = true;
    void safeInvoke<string>("shell_version").then(
      (v) => alive && setAppVersion(v || ""),
    );
    return () => {
      alive = false;
    };
  }, []);

  useErrorNoticeEffect(c.error, { key: "settings-config", feature: "settings" });
  useErrorNoticeEffect(readDiagnostic(updateLine) ? updateLine : "", { key: "settings-update", feature: "update" });

  return (
    <PagePad width="read">
      <PageHead
        title={t("nav.settings")}
        actions={
          <>
            <SearchBox
              fit
              value={query}
              onChange={setQuery}
              placeholder={t("settings.search")}
              ariaLabel={t("settings.search")}
              className={layout.isPhone ? "w-full" : "w-[240px]"}
            />
            {onOpenCommunity ? (
              <Btn onClick={() => onOpenCommunity()}>{t("s.contactCommunity")}</Btn>
            ) : null}
          </>
        }
      />
      <div className="mt-3">
        <Filters
          value={(needle ? "" : tab) as TabKey}
          options={TAB_KEYS.map((k) => ({ id: k, label: tabLabels[k] }))}
          onChange={(next) => {
            setQuery("");
            setTab(next);
          }}
        />
      </div>
      {c.restartKeys.length ? (
        <Warn
          className="mt-4"
          action={<Btn onClick={c.clearRestartNotice}>{t("s.cb63c62e50")}</Btn>}
        >
          {t("s.63bb17a9d2")}
        </Warn>
      ) : null}

      {!c.loaded ? (
        <p className="text-[12.5px] text-[var(--meta)] mt-6">{t("s.49fd445d8b")}</p>
      ) : null}

      {/* 分类按标签顺序左右切换，表单更新保留当前内容。 */}
      <CatalogTransition scope={needle ? "search" : tab} order={needle ? undefined : TAB_KEYS}>
        <>
          <div className="settings-results">
            {c.loaded && shown("appearance") ? (
              <Section label={tabLabels.appearance} needle={needle}>
                <Block title={tabLabels.appearance} className="!mt-6">
                  <SettingCard>
                    <Setting
                      label={t("settings.language")}
                      tip={t("settings.languageTip")}
                      inline
                      control={
                        <Select
                          width={150}
                          value={locale}
                          options={LOCALES.map((l) => ({
                            id: l.id,
                            label: t(l.labelKey),
                          }))}
                          onChange={(v) => {
                            // LOCALES 已列全量；非法值忽略
                            if (LOCALES.some((l) => l.id === v)) {
                              setLocale(v as LocaleCode);
                              c.set("ui_locale", v, true);
                              // 设置里改过语言也算确认过，避免误触发首次引导。
                              c.set("ui_locale_picked", true, true);
                            }
                          }}
                        />
                      }
                    />
                    <Setting
                      label={t("settings.theme")}
                      inline
                      control={
                        <Select
                          width={150}
                          value={c.str("theme_mode", "system")}
                          options={[
                            { id: "system", label: t("settings.themeSystem") },
                            { id: "light", label: t("settings.themeLight") },
                            { id: "dark", label: t("settings.themeDark") },
                          ]}
                          onChange={(v) => {
                            c.set("theme_mode", v, true);
                            const el = document.documentElement;
                            if (v === "system") el.removeAttribute("data-theme");
                            else el.setAttribute("data-theme", v);
                          }}
                        />
                      }
                    />
                    <Setting
                      label={t("s.e5c12c3be5")}
                      tip={TIPS.wallpaper_path}
                      control={
                        <div className="flex items-center gap-2.5 flex-wrap">
                          <Btn onClick={() => void pickWallpaper(c.set)}>{t("s.18104edf89")}</Btn>
                          {c.str("wallpaper_path") ? (
                            <>
                              <span className="text-[12.5px] text-[var(--meta)] max-w-[280px] truncate">
                                {c.str("wallpaper_path")}
                              </span>
                              <Btn onClick={() => c.set("wallpaper_path", "", true)}>{t("s.7b15e5e8e7")}</Btn>
                            </>
                          ) : (
                            <span className="text-[12.5px] text-[var(--meta)]">{t("s.55a04b58cd")}</span>
                          )}
                        </div>
                      }
                    />
                    <Setting
                      label={t("s.910adcad16")}
                      tip={TIPS.wallpaper_blur}
                      control={
                        <Slider
                          value={c.num("wallpaper_blur", 40)}
                          min={0}
                          max={100}
                          step={1}
                          onChange={(v) => c.set("wallpaper_blur", v)}
                          format={(v) => `${v}%`}
                        />
                      }
                    />
                    <Setting
                      label={t("s.b4efb6cdcf")}
                      tip={TIPS.wallpaper_opacity}
                      control={
                        <Slider
                          value={c.num("wallpaper_opacity", 70)}
                          min={0}
                          max={100}
                          step={1}
                          onChange={(v) => c.set("wallpaper_opacity", v)}
                          format={(v) => `${v}%`}
                        />
                      }
                    />
                    <Setting
                      label={t("settings.bannerText")}
                      control={
                        <div className="flex items-center gap-2.5 flex-wrap">
                          <TextInput
                            fit={!layout.isPhone}
                            type="text"
                            maxLength={40}
                            className={layout.isPhone ? "w-full" : "w-[260px]"}
                            placeholder={t("settings.bannerTextPlaceholder")}
                            value={c.str("home_banner_text")}
                            onChange={(v) => c.set("home_banner_text", v)}
                          />
                          {c.str("home_banner_text") ? (
                            <Btn onClick={() => c.set("home_banner_text", "", true)}>
                              {t("settings.bannerTextReset")}
                            </Btn>
                          ) : null}
                        </div>
                      }
                    />
                    <Setting
                      label={t("settings.bannerSub")}
                      control={
                        <div className="flex items-center gap-2.5 flex-wrap">
                          <TextInput
                            fit={!layout.isPhone}
                            type="text"
                            maxLength={60}
                            className={layout.isPhone ? "w-full" : "w-[260px]"}
                            placeholder={t("settings.bannerSubPlaceholder")}
                            value={c.str("home_banner_sub")}
                            onChange={(v) => c.set("home_banner_sub", v)}
                          />
                          {c.str("home_banner_sub") ? (
                            <Btn onClick={() => c.set("home_banner_sub", "", true)}>
                              {t("settings.bannerTextReset")}
                            </Btn>
                          ) : null}
                        </div>
                      }
                    />
                    <Setting
                      label={t("settings.bannerOpacity")}
                      control={
                        <Slider
                          value={c.num("home_banner_opacity", 100)}
                          min={20}
                          max={100}
                          step={1}
                          onChange={(v) => c.set("home_banner_opacity", v)}
                          format={(v) => `${v}%`}
                        />
                      }
                    />
                  </SettingCard>
                </Block>
              </Section>
            ) : null}

            {c.loaded && shown("general") ? (
              <Section label={tabLabels.general} needle={needle}>
                <Block title={t("s.f1484fa78b")} className="!mt-6">
                  <SettingCard>
                    <Setting
                      label={t("s.f0ace6ccbe")}
                      tip={TIPS.close_action}
                      inline
                      control={
                        <Select
                          width={170}
                          value={c.str("close_action", "ask")}
                          options={[
                            { id: "ask", label: t("s.393704c0f8") },
                            { id: "tray", label: t("s.aea56dcdfe") },
                            { id: "exit", label: t("s.0dd68a51dd") },
                          ]}
                          onChange={(v) => c.set("close_action", v, true)}
                        />
                      }
                    />
                    <SwitchSetting
                      label={t("settings.autoStart")}
                      checked={autoStart}
                      disabled={autoStartBusy}
                      onChange={(v) => {
                        if (autoStartBusy) return;
                        setAutoStartBusy(true);
                        try {
                          invoke("autostart_set", { enabled: v })
                            .then(() => setAutoStart(v))
                            // 写失败（权限/注册表异常）回读真实状态，开关跟着
                            // 注册表走，不假装改成了。
                            .catch(() => {
                              void invoke<{ enabled: boolean }>("autostart_get").then((s) =>
                                setAutoStart(s.enabled),
                              );
                            })
                            .finally(() => setAutoStartBusy(false));
                        } catch {
                          // 浏览器预览没有 Tauri 后端，开关保持原样即可。
                          setAutoStartBusy(false);
                        }
                      }}
                    />
                    <SwitchSetting
                      label={t("settings.compatRender")}
                      tip={t("settings.compatRenderTip")}
                      checked={c.cfg.ui_compat_render === true}
                      onChange={(v) => c.set("ui_compat_render", v, true)}
                    />
                    {/* 全局快捷键。`hotkeys_apply` 一直注册着却没有任何入口 ——
                        CmdOrCtrl+F11 抢在系统层面，用户既关不掉也改不了，而全局
                        快捷键是独占的：被抢走的组合在别的软件里就按不出来了。
                        这个产品只剩「显示/隐藏主界面」一条（其余八条是 RVC 实时
                        变声的动作，早就从 HOTKEYS 里去掉了），所以不另开一页，
                        就放在常规里。 */}
                    <SwitchSetting
                      label={t("settings.hotkeys")}
                      tip={t("settings.hotkeysTip")}
                      desc={hotkeyNote}
                      checked={c.cfg.hotkeys_enabled === true}
                      onChange={(v) => {
                        // 先等写盘落地再注册。Rust 那边是从配置文件里读组合键的，
                        // 不 await 的话注册用的还是上一个值 —— useConfig.set 的
                        // 注释里点名说的就是这条路径。
                        void c.set("hotkeys_enabled", v, true).then(() => applyHotkeys(v));
                      }}
                    />
                    <Setting
                      label={t("settings.hotkeyToggleWindow")}
                      tip={t("settings.hotkeyToggleWindowTip")}
                      inline
                      control={
                        <div className={layout.isPhone ? "w-full" : "w-[190px]"}>
                          <TextInput
                            value={c.str("hotkey_toggle_window", "CmdOrCtrl+F11")}
                            // 打字时走 220ms 合并写，别每敲一个字符落一次盘。
                            onChange={(next) => void c.set("hotkey_toggle_window", next)}
                            // 改完立刻重注册。不重注册的话设置页显示新组合、系统里
                            // 还挂着旧的，要等下次重启才对得上。同样要等写盘先落地。
                            onBlur={() => {
                              if (c.cfg.hotkeys_enabled !== true) return;
                              void c.set("hotkey_toggle_window", c.str("hotkey_toggle_window", "CmdOrCtrl+F11"), true)
                                .then(() => applyHotkeys(true));
                            }}
                            spellCheck={false}
                            aria-label={t("settings.hotkeyToggleWindow")}
                          />
                        </div>
                      }
                    />
                    <SwitchSetting
                      label={t("s.3ff3e5ff9b")}
                      tip={`${t("s.dc3f6fc6fd")}\n${TIPS.telemetry_opt_in}`}
                      checked={c.cfg.telemetry_opt_in === true}
                      onChange={(v) => c.set("telemetry_opt_in", v, true)}
                    />
                    <Setting
                      label={t("settings.hfEndpoint")}
                      tip={t("settings.hfEndpointTip")}
                      inline
                      control={
                        <Select
                          width={220}
                          value={(() => {
                            const v = c.str("hf_endpoint", "");
                            if (
                              v === "" ||
                              v === "https://hf-mirror.com" ||
                              v === "https://hf-cdn.sufy.com"
                            ) {
                              return v;
                            }
                            // 旧自定义值仍可选中显示
                            return v;
                          })()}
                          options={[
                            { id: "", label: t("settings.hfEndpointDefault") },
                            { id: "https://hf-cdn.sufy.com", label: "hf-cdn.sufy.com" },
                            { id: "https://hf-mirror.com", label: "hf-mirror.com" },
                            // 若用户 app_config 里有非预设值，补进列表避免 Select 空白
                            ...(() => {
                              const v = c.str("hf_endpoint", "");
                              if (
                                v &&
                                v !== "https://hf-mirror.com" &&
                                v !== "https://hf-cdn.sufy.com"
                              ) {
                                return [{ id: v, label: v }];
                              }
                              return [] as { id: string; label: string }[];
                            })(),
                          ]}
                          onChange={(v) => c.set("hf_endpoint", v, true)}
                        />
                      }
                    />
                  </SettingCard>
                </Block>
              </Section>
            ) : null}

            {c.loaded && shown("update") ? (
              <Section label={tabLabels.update} needle={needle}>
                <Block title={t("s.f0332ff72a")} className="!mt-6">
                  <SettingCard>
                    {/* 当前版本单独一行，常驻。
                        以前这一整块只有一个按钮，点完什么都不变（desc 被 inline 版
                        吞了），于是「我到底是不是最新的」这个问题在设置页里根本
                        没有答案。版本号摆出来，起码有一半答案是白纸黑字的。 */}
                    <Setting
                      label={t("s.46e66f6321")}
                      inline
                      control={
                        <span className="text-[13px] text-[var(--ink-muted)] tabular-nums">
                          {appVersion || t("s.valueLoading")}
                        </span>
                      }
                    />
                    <Setting
                      label={t("s.a6df38586d")}
                      tip={`${t("s.5fe7a5211b")}\n${t("s.6c26ecbfb3")}`}
                      desc={readDiagnostic(updateLine) ? undefined : updateLine || t("s.1fd4658c44")}
                      inline
                      control={
                        <Btn onClick={onCheckUpdate} busy={updateBusy}>
                          {updateBusy ? t("s.5fc65af5b3") : t("s.72523c6421")}
                        </Btn>
                      }
                    />
                  </SettingCard>
                </Block>
              </Section>
            ) : null}

            {shown("credits") ? (
              <Section label={tabLabels.credits} needle={needle}>
                <Credits />
              </Section>
            ) : null}
          </div>
          {needle ? (
            <p className="hidden [.settings-results:not(:has([data-setting]))+&]:block text-[13px] text-[var(--ink-muted)] mt-6 mb-0">
              {t("settings.searchNoHit")}
            </p>
          ) : null}
        </>
      </CatalogTransition>
    </PagePad>
  );
}

export const SettingsPage = memo(SettingsPageImpl);
