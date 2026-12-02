// @vitest-environment happy-dom
import { act, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mount } from "../test/dom";

const { isLanMock } = vi.hoisted(() => ({
  isLanMock: vi.fn(() => false),
}));

vi.mock("../lib/host", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/host")>();
  return {
    ...actual,
    isLan: isLanMock,
  };
});

import { Modal } from "./Modal";
import { Select } from "./controls";

function setViewportWidth(width: number) {
  const original = window.matchMedia;
  window.matchMedia = ((query: string) => {
    const min = /\(min-width:\s*(\d+)px\)/.exec(query);
    const matches = min ? width >= Number(min[1]) : false;
    return {
      media: query,
      matches,
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => true,
    } as unknown as MediaQueryList;
  }) as typeof window.matchMedia;
  return () => {
    window.matchMedia = original;
  };
}

let restoreMedia: (() => void) | null = null;
afterEach(() => {
  restoreMedia?.();
  restoreMedia = null;
  isLanMock.mockReset();
  isLanMock.mockReturnValue(false);
});

describe("Modal adaptive layer", () => {
  it("renders classic centered modal scrim outside LAN phone mode", () => {
    restoreMedia = setViewportWidth(375);
    isLanMock.mockReturnValue(false);

    const mounted = mount(
      <Modal open onBackdrop={() => {}}>
        <div data-testid="body">Desktop dialog</div>
      </Modal>,
    );
    try {
      expect(document.body.querySelector(".modal-scrim")).not.toBeNull();
      expect(document.body.querySelector(".sheet")).toBeNull();
      expect(document.body.querySelector("[data-testid='body']")?.textContent).toBe("Desktop dialog");
    } finally {
      mounted.unmount();
    }
  });

  it("renders BottomSheet on LAN phone viewport and closes on scrim click", () => {
    restoreMedia = setViewportWidth(375);
    isLanMock.mockReturnValue(true);
    const onBackdrop = vi.fn();

    const mounted = mount(
      <Modal open label="Edit role" onBackdrop={onBackdrop}>
        <div data-testid="body">Mobile dialog</div>
      </Modal>,
    );
    try {
      expect(document.body.querySelector(".modal-scrim")).toBeNull();
      const sheet = document.body.querySelector(".sheet");
      expect(sheet).not.toBeNull();
      expect(sheet?.getAttribute("aria-label")).toBe("Edit role");
      expect(sheet?.querySelector(".lan-sheet-content [data-testid='body']")?.textContent).toBe("Mobile dialog");

      const scrim = document.body.querySelector<HTMLElement>(".sheet-scrim")!;
      act(() => scrim.click());
      expect(onBackdrop).toHaveBeenCalledTimes(1);
    } finally {
      mounted.unmount();
    }
  });

  it("locks BottomSheet dismissal when onBackdrop is omitted", () => {
    restoreMedia = setViewportWidth(375);
    isLanMock.mockReturnValue(true);

    const mounted = mount(
      <Modal open label="Locked dialog">
        <div>Busy</div>
      </Modal>,
    );
    try {
      const grip = document.body.querySelector(".sheet-grip");
      expect(grip?.hasAttribute("data-locked")).toBe(true);
    } finally {
      mounted.unmount();
    }
  });

  it("keeps desktop modal on LAN wide viewport (>= 1024px)", () => {
    restoreMedia = setViewportWidth(1280);
    isLanMock.mockReturnValue(true);

    const mounted = mount(
      <Modal open onBackdrop={() => {}}>
        <div>Wide web modal</div>
      </Modal>,
    );
    try {
      expect(document.body.querySelector(".modal-scrim")).not.toBeNull();
      expect(document.body.querySelector(".sheet")).toBeNull();
    } finally {
      mounted.unmount();
    }
  });
});

describe("Select adaptive option sheet", () => {
  const OPTIONS = [
    { id: "zh", label: "Chinese" },
    { id: "ja", label: "Japanese" },
    { id: "en", label: "English" },
  ];

  it("renders bottom option sheet on LAN phone viewport and updates selection", () => {
    restoreMedia = setViewportWidth(375);
    isLanMock.mockReturnValue(true);
    const onChange = vi.fn();

    function Harness() {
      const [val, setVal] = useState("zh");
      return (
        <Select
          value={val}
          ariaLabel="Language"
          options={OPTIONS}
          onChange={(next) => {
            setVal(next);
            onChange(next);
          }}
        />
      );
    }

    const mounted = mount(<Harness />);
    try {
      const trigger = mounted.container.querySelector<HTMLButtonElement>("button[role='combobox']")!;
      expect(trigger).not.toBeNull();
      expect(trigger.textContent).toContain("Chinese");

      act(() => trigger.click());
      const sheet = document.body.querySelector(".sheet");
      expect(sheet).not.toBeNull();
      const opts = [...document.body.querySelectorAll<HTMLButtonElement>(".sheet [role='option']")];
      expect(opts).toHaveLength(3);
      expect(opts[0].getAttribute("aria-selected")).toBe("true");

      act(() => opts[1].click());
      expect(onChange).toHaveBeenCalledWith("ja");
      expect(trigger.textContent).toContain("Japanese");
    } finally {
      mounted.unmount();
    }
  });

  it("keeps standard Dropdown outside LAN phone mode", () => {
    restoreMedia = setViewportWidth(375);
    isLanMock.mockReturnValue(false);

    const mounted = mount(
      <Select value="zh" options={OPTIONS} onChange={() => {}} />,
    );
    try {
      expect(mounted.container.querySelector(".lan-select-trigger")).toBeNull();
      const btn = mounted.container.querySelector<HTMLButtonElement>("button[aria-haspopup='listbox']")!;
      expect(btn).not.toBeNull();
      act(() => btn.click());
      expect(document.body.querySelector(".sheet")).toBeNull();
      expect(document.body.querySelector("[data-popover]")).not.toBeNull();
    } finally {
      mounted.unmount();
    }
  });
});
