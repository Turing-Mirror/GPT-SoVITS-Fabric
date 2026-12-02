import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { isLan } from "../lib/host";
import { SegmentControl } from "./SegmentControl";
import { navPages, type PageId } from "../lib/nav";
import { useI18n } from "../i18n";
import logo from "../assets/brand/gsvf-main-logo.svg";

/** 产品名与页签之间至少留出的距离。 */
const NAME_GAP = 16;
/** 截短后的页签名至少保留的宽度。 */
const MIN_LABEL = 28;

/**
 * 页签名总宽度要压到 target 以内时，每个名字最多能占多宽：
 * 短的名字原样保留，只把最长的几个截到同一宽度。
 */
function labelCap(widths: number[], target: number): number | null {
  const sorted = [...widths].sort((a, b) => a - b);
  let left = target;
  for (let i = 0; i < sorted.length; i++) {
    const rest = sorted.length - i;
    if (sorted[i] * rest > left) return Math.max(MIN_LABEL, Math.floor(left / rest));
    left -= sorted[i];
  }
  return null;
}

type Props = {
  page: PageId;
  onPage: (id: PageId) => void;
  plazaUnread?: boolean;
  compactNav?: boolean;
  /** 网页端手机布局：显示 44px 轻顶栏与当前页名。 */
  phone?: boolean;
  /** 拨动底部转盘时的预览页，优先显示其标题。 */
  previewPage?: PageId | null;
};

export function TitleBar({
  page,
  onPage,
  plazaUnread = true,
  compactNav = false,
  phone = false,
  previewPage = null,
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

  // 窗口窄、页签放不下时逐级让位：先隐藏产品名，仍不够再截短最长的页签名。
  const headerRef = useRef<HTMLElement>(null);
  const nameRef = useRef<HTMLSpanElement>(null);
  const navRef = useRef<HTMLDivElement>(null);
  const nameWidth = useRef(0);
  const [showName, setShowName] = useState(true);
  /** cut[i]：第 i 个页签名截到 cap 宽并渐隐。 */
  const [fade, setFade] = useState<{ cap: number; cut: boolean[] } | null>(null);
  useLayoutEffect(() => {
    if (phone) return;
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
      // 只量按钮里的名字，不量滑块镜片里那一份副本。scrollWidth 是截短前的全宽。
      const labels = [...seg.querySelectorAll<HTMLElement>("[role=tab] [data-tab-label]")];
      const natural = labels.map((el) => el.scrollWidth);
      const chrome = seg.offsetWidth - labels.reduce((sum, el) => sum + el.offsetWidth, 0);
      const full = chrome + natural.reduce((sum, w) => sum + w, 0);
      setShowName(full + nameWidth.current + NAME_GAP <= room);
      const cap = full <= room ? null : labelCap(natural, room - chrome);
      const next = cap == null ? null : { cap, cut: natural.map((w) => w > cap) };
      setFade((prev) => (JSON.stringify(prev) === JSON.stringify(next) ? prev : next));
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(header);
    const seg = nav.querySelector("[role=tablist]");
    if (seg) ro.observe(seg);
    return () => ro.disconnect();
  }, [locale, pages.length, phone]);

  if (phone) {
    const activeId = previewPage ?? page;
    const title = pages.find((p) => p.id === activeId)?.label ?? "";
    return (
      <header className="lan-phone-bar flex-none flex items-center gap-2 border-b border-[var(--hairline)] bg-[var(--surface)]">
        <img
          src={logo}
          alt=""
          draggable={false}
          className="w-6 h-6 select-none flex-none"
        />
        <h1 className="m-0 flex-1 min-w-0 text-center text-[15px] font-semibold text-[var(--ink)] truncate">
          {title}
        </h1>
        <span aria-hidden className="w-6 flex-none" />
      </header>
    );
  }

  const options = pages.map((p, i) => {
    const cut = fade?.cut[i] ? fade.cap : null;
    return {
      id: p.id as PageId,
      label: (
        <span className="inline-flex items-center">
          {/* 截短后的渐隐与全文提示由 FadeOverflow 负责。 */}
          <span
            data-tab-label
            data-fade
            className="block overflow-hidden whitespace-nowrap"
            style={cut == null ? undefined : { maxWidth: cut }}
          >
            {p.label}
          </span>
          {"badge" in p && p.badge && plazaUnread ? (
            <span
              className="inline-block w-[5px] h-[5px] rounded-full bg-[var(--notify)] ml-1.5 align-middle animate-[pulse_2.4s_var(--ease)_infinite]"
              aria-label={t("nav.newContent")}
            />
          ) : null}
        </span>
      ),
    };
  });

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
      {showName ? (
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
          />
        </div>

        {!isLan() ? <div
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
        </div> : null}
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
