import { useEffect, useState } from "react";
import { BREAKPOINTS } from "../trm";
import { isLan } from "./host";

/**
 * 网页端响应式断点（集中维护）。
 *
 * - 宽度 >= 1024px：现有桌面布局；
 * - 768px..1023px：平板 / 窄窗布局（侧栏可折叠、双列自适应）；
 * - 宽度 < 768px：手机布局（轻顶栏、底部转盘导航、底部面板）。
 *
 * 桌面软件（!isLan()）始终保持桌面布局，不触发任何窄屏切换。
 */
export const LAYOUT_BREAKPOINTS = {
  phoneMax: BREAKPOINTS.medium - 1,
  tabletMin: BREAKPOINTS.medium,
  tabletMax: BREAKPOINTS.wide - 1,
  desktopMin: BREAKPOINTS.wide,
} as const;

export type LayoutTier = "phone" | "tablet" | "desktop";

export type LanLayout = {
  lan: boolean;
  tier: LayoutTier;
  isPhone: boolean;
  isTablet: boolean;
  isDesktop: boolean;
  isCompact: boolean;
  coarse: boolean;
  hover: boolean;
};

const QUERIES = {
  tablet: `(min-width: ${LAYOUT_BREAKPOINTS.tabletMin}px)`,
  desktop: `(min-width: ${LAYOUT_BREAKPOINTS.desktopMin}px)`,
  coarse: "(pointer: coarse)",
  hover: "(hover: hover)",
} as const;

/** 按视口宽度与宿主模式计算当前布局档位。 */
export function layoutTierForWidth(width: number, lan = isLan()): LayoutTier {
  if (!lan) return "desktop";
  if (width < LAYOUT_BREAKPOINTS.tabletMin) return "phone";
  if (width < LAYOUT_BREAKPOINTS.desktopMin) return "tablet";
  return "desktop";
}

function queryMatches(query: string, fallback: boolean): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return fallback;
  return window.matchMedia(query).matches;
}

function readLayout(lan: boolean): LanLayout {
  const coarse = queryMatches(QUERIES.coarse, false);
  const hover = queryMatches(QUERIES.hover, true);
  if (!lan) {
    return {
      lan: false,
      tier: "desktop",
      isPhone: false,
      isTablet: false,
      isDesktop: true,
      isCompact: false,
      coarse,
      hover,
    };
  }
  const tier: LayoutTier = queryMatches(QUERIES.desktop, true)
    ? "desktop"
    : queryMatches(QUERIES.tablet, true)
      ? "tablet"
      : "phone";
  return {
    lan: true,
    tier,
    isPhone: tier === "phone",
    isTablet: tier === "tablet",
    isDesktop: tier === "desktop",
    isCompact: tier !== "desktop",
    coarse,
    hover,
  };
}

/** 订阅当前网页端布局档位。桌面软件下恒为 desktop，不随窗口宽度切换。 */
export function useLanLayout(lanOverride?: boolean): LanLayout {
  const lan = lanOverride ?? isLan();
  const [layout, setLayout] = useState<LanLayout>(() => readLayout(lan));

  useEffect(() => {
    const sync = () => {
      const next = readLayout(lan);
      setLayout((prev) =>
        prev.lan === next.lan &&
        prev.tier === next.tier &&
        prev.coarse === next.coarse &&
        prev.hover === next.hover
          ? prev
          : next,
      );
    };
    sync();
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return;
    const lists = Object.values(QUERIES).map((q) => window.matchMedia(q));
    for (const list of lists) list.addEventListener("change", sync);
    window.addEventListener("resize", sync);
    return () => {
      for (const list of lists) list.removeEventListener("change", sync);
      window.removeEventListener("resize", sync);
    };
  }, [lan]);

  return layout;
}

/** 将网页端当前布局档位写入根元素属性，供样式精准作用域生效；桌面端不写入任何属性。 */
export function useSyncLanLayout(layout: LanLayout) {
  useEffect(() => {
    const root = typeof document !== "undefined" ? document.documentElement : null;
    if (!root) return;
    if (layout.lan) {
      root.dataset.lanLayout = layout.tier;
    } else {
      delete root.dataset.lanLayout;
    }
    return () => {
      delete root.dataset.lanLayout;
    };
  }, [layout.lan, layout.tier]);
}
