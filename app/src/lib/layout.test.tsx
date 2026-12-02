// @vitest-environment happy-dom
import { act } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { mount, mountHook } from "../test/dom";
import {
  LAYOUT_BREAKPOINTS,
  layoutTierForWidth,
  useLanLayout,
  useSyncLanLayout,
} from "./layout";

function installViewportMock(initialWidth: number, options?: { coarse?: boolean; hover?: boolean }) {
  let width = initialWidth;
  let coarse = options?.coarse ?? false;
  let hover = options?.hover ?? true;
  const listeners = new Map<string, Set<() => void>>();

  const evaluate = (query: string) => {
    const min = /\(min-width:\s*(\d+)px\)/.exec(query);
    if (min) return width >= Number(min[1]);
    if (query === "(pointer: coarse)") return coarse;
    if (query === "(hover: hover)") return hover;
    return false;
  };

  const original = window.matchMedia;
  window.matchMedia = ((query: string) => {
    if (!listeners.has(query)) listeners.set(query, new Set());
    const set = listeners.get(query)!;
    return {
      media: query,
      get matches() {
        return evaluate(query);
      },
      onchange: null,
      addEventListener: (_type: string, fn: () => void) => set.add(fn),
      removeEventListener: (_type: string, fn: () => void) => set.delete(fn),
      addListener: (fn: () => void) => set.add(fn),
      removeListener: (fn: () => void) => set.delete(fn),
      dispatchEvent: () => true,
    } as unknown as MediaQueryList;
  }) as typeof window.matchMedia;

  const setWidth = (next: number) => {
    width = next;
    act(() => {
      for (const set of listeners.values()) {
        for (const fn of set) fn();
      }
      window.dispatchEvent(new Event("resize"));
    });
  };

  const restore = () => {
    window.matchMedia = original;
  };

  return { setWidth, setInput: (c: boolean, h: boolean) => { coarse = c; hover = h; setWidth(width); }, restore };
}

let restoreMock: (() => void) | null = null;
afterEach(() => {
  restoreMock?.();
  restoreMock = null;
  delete document.documentElement.dataset.lanLayout;
});

describe("layoutTierForWidth", () => {
  it("uses centralized 768 and 1024 breakpoints in LAN web mode", () => {
    expect(LAYOUT_BREAKPOINTS.tabletMin).toBe(768);
    expect(LAYOUT_BREAKPOINTS.desktopMin).toBe(1024);

    expect(layoutTierForWidth(375, true)).toBe("phone");
    expect(layoutTierForWidth(767, true)).toBe("phone");
    expect(layoutTierForWidth(768, true)).toBe("tablet");
    expect(layoutTierForWidth(1023, true)).toBe("tablet");
    expect(layoutTierForWidth(1024, true)).toBe("desktop");
    expect(layoutTierForWidth(1280, true)).toBe("desktop");
  });

  it("always returns desktop when not in LAN web mode", () => {
    expect(layoutTierForWidth(375, false)).toBe("desktop");
    expect(layoutTierForWidth(768, false)).toBe("desktop");
    expect(layoutTierForWidth(1280, false)).toBe("desktop");
  });
});

describe("useLanLayout", () => {
  it("switches reactively across phone, tablet, and desktop widths in LAN mode", () => {
    const mock = installViewportMock(375, { coarse: true, hover: false });
    restoreMock = mock.restore;

    const mounted = mountHook(() => useLanLayout(true));
    try {
      expect(mounted.result.current.tier).toBe("phone");
      expect(mounted.result.current.isPhone).toBe(true);
      expect(mounted.result.current.isTablet).toBe(false);
      expect(mounted.result.current.isCompact).toBe(true);

      mock.setWidth(768);
      expect(mounted.result.current.tier).toBe("tablet");
      expect(mounted.result.current.isPhone).toBe(false);
      expect(mounted.result.current.isTablet).toBe(true);
      expect(mounted.result.current.isCompact).toBe(true);

      mock.setWidth(1024);
      expect(mounted.result.current.tier).toBe("desktop");
      expect(mounted.result.current.isDesktop).toBe(true);
      expect(mounted.result.current.isCompact).toBe(false);

      mock.setWidth(640);
      expect(mounted.result.current.tier).toBe("phone");
      expect(mounted.result.current.isPhone).toBe(true);
    } finally {
      mounted.unmount();
    }
  });

  it("stays desktop and leaves root data attribute unset when not in LAN mode", () => {
    const mock = installViewportMock(375);
    restoreMock = mock.restore;

    function Probe() {
      const layout = useLanLayout(false);
      useSyncLanLayout(layout);
      return <span data-tier={layout.tier} />;
    }

    const mounted = mount(<Probe />);
    try {
      expect(mounted.container.querySelector("span")?.dataset.tier).toBe("desktop");
      expect(document.documentElement.dataset.lanLayout).toBeUndefined();
    } finally {
      mounted.unmount();
    }
  });

  it("syncs data-lan-layout on the root element in LAN mode and cleans up on unmount", () => {
    const mock = installViewportMock(375);
    restoreMock = mock.restore;

    function Probe() {
      const layout = useLanLayout(true);
      useSyncLanLayout(layout);
      return null;
    }

    const mounted = mount(<Probe />);
    expect(document.documentElement.dataset.lanLayout).toBe("phone");

    mock.setWidth(900);
    expect(document.documentElement.dataset.lanLayout).toBe("tablet");

    mock.setWidth(1280);
    expect(document.documentElement.dataset.lanLayout).toBe("desktop");

    mounted.unmount();
    expect(document.documentElement.dataset.lanLayout).toBeUndefined();
  });
});
