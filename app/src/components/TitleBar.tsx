import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { SegmentControl } from "./SegmentControl";
import { navPages, type PageId } from "../lib/nav";
import { useI18n } from "../i18n";
import logo from "../assets/brand/gsvf-main-logo.svg";

/** 0：全部显示；1：隐藏产品名；2：再收紧页签左右内边距。 */
type Fit = 0 | 1 | 2;
/** 产品名与页签之间至少留出的距离。 */
const NAME_GAP = 16;
/** 收紧后每个页签省出的宽度：左右内边距各从 16px 减到 10px。 */
const DENSE_SAVING = 12;
const DENSE_TABS = "[&_.block]:px-2.5";

type Props = {
  page: PageId;
  onPage: (id: PageId) => void;
  plazaUnread?: boolean;
  compactNav?: boolean;
};

export function TitleBar({
  page,
  onPage,
  plazaUnread = true,
  compactNav = false,
}: Props) {
  const { t, locale } = useI18n();
  const win = () => {
    try {
      return getCurrentWindow();
    } catch {
      return null;
    }
  };

  // locale in deps so labels re-resolve when language changes
  const pages = navPages();
  void locale;

  // 窗口窄、页签放不下时逐级让位：先隐藏产品名，仍不够再收紧页签间距。
  const headerRef = useRef<HTMLElement>(null);
  const nameRef = useRef<HTMLSpanElement>(null);
  const navRef = useRef<HTMLDivElement>(null);
  const nameWidth = useRef(0);
  const [fit, setFit] = useState<Fit>(0);
  const fitRef = useRef<Fit>(0);
  useLayoutEffect(() => {
    const header = headerRef.current;
    const nav = navRef.current;
    if (!header || !nav) return;
    const measure = () => {
      if (nameRef.current) nameWidth.current = nameRef.current.offsetWidth;
      const seg = nav.querySelector<HTMLElement>("[role=tablist]");
      const tail = nav.nextElementSibling as HTMLElement | null;
      if (!seg || !tail) return;
      const style = getComputedStyle(header);
      const used = [...header.children]
        .filter((el) => el !== nameRef.current && el !== nav.parentElement)
        .reduce((sum, el) => sum + (el as HTMLElement).offsetWidth + parseFloat(getComputedStyle(el).marginRight), 0);
      const room =
        header.clientWidth -
        parseFloat(style.paddingLeft) -
        parseFloat(style.paddingRight) -
        used -
        tail.offsetWidth -
        parseFloat(getComputedStyle(tail).marginLeft);
      const tabs = seg.querySelectorAll("[role=tab]").length;
      const full = seg.offsetWidth + (fitRef.current === 2 ? DENSE_SAVING * tabs : 0);
      const next: Fit = full + nameWidth.current + NAME_GAP <= room ? 0 : full <= room ? 1 : 2;
      if (next !== fitRef.current) {
        fitRef.current = next;
        setFit(next);
      }
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(header);
    const seg = nav.querySelector("[role=tablist]");
    if (seg) ro.observe(seg);
    return () => ro.disconnect();
  }, [locale, pages.length]);

  const options = pages.map((p) => ({
    id: p.id as PageId,
    label: (
      <span className="inline-flex items-center">
        {p.label}
        {"badge" in p && p.badge && plazaUnread ? (
          <span
            className="inline-block w-[5px] h-[5px] rounded-full bg-[var(--notify)] ml-1.5 align-middle animate-[pulse_2.4s_var(--ease)_infinite]"
            aria-label={t("nav.newContent")}
          />
        ) : null}
      </span>
    ),
  }));

  return (
    <header
      ref={headerRef}
      className="flex-none h-[60px] flex items-center pl-[22px] pr-2"
      data-tauri-drag-region
    >
      <img
        src={logo}
        alt=""
        draggable={false}
        data-tauri-drag-region
        className="h-8 w-8 mr-2 select-none flex-none"
      />
      {fit === 0 ? (
        <span
          ref={nameRef}
          data-tauri-drag-region
          className="text-[13px] font-medium whitespace-nowrap select-none flex-none"
        >
          GPT-SoVITS Fabric
        </span>
      ) : null}

      <div className="ml-auto flex items-center min-w-0" data-tauri-drag-region>
        <div
          ref={navRef}
          className="min-w-0"
          onPointerDown={(e) => e.stopPropagation()}
        >
          <SegmentControl
            role="tablist"
            options={options}
            value={page}
            onChange={onPage}
            compact={compactNav}
            className={fit === 2 ? DENSE_TABS : ""}
          />
        </div>

        <div
          className="native-window-controls flex text-[var(--meta)] ml-3.5"
          onPointerDown={(e) => e.stopPropagation()}
        >
          <WinBtn
            label={t("window.minimize")}
            onClick={() => void win()?.minimize()}
          >
            —
          </WinBtn>
          <WinBtn
            label={t("window.maximize")}
            onClick={() => void win()?.toggleMaximize()}
          >
            □
          </WinBtn>
          <WinBtn
            label={t("window.close")}
            danger
            onClick={() => void win()?.close()}
          >
            ✕
          </WinBtn>
        </div>
      </div>
    </header>
  );
}

function WinBtn({
  children,
  label,
  onClick,
  danger = false,
}: {
  children: ReactNode;
  label: string;
  onClick: () => void;
  danger?: boolean;
}) {
  return (
    <button
      type="button"
      aria-label={label}
      onClick={onClick}
      className={[
        "w-10 h-[34px] grid place-items-center text-xs rounded-md border-0 bg-transparent cursor-pointer",
        "text-[var(--meta)] transition-[background,color] duration-200 ease-[var(--ease)]",
        danger
          ? "hover:bg-[var(--danger-fill)] hover:text-[var(--accent-ink)]"
          : "hover:bg-[color-mix(in_srgb,var(--ink)_6%,transparent)] hover:text-[var(--ink)]",
      ].join(" ")}
    >
      {children}
    </button>
  );
}
