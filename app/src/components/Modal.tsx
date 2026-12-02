import { useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useExit } from "../hooks/useExit";
import { t } from "../i18n/t";
import { useLanLayout } from "../lib/layout";
import { BottomSheet, usePageActive } from "../trm";
import { useLeaving } from "./Presence";

const NOOP = () => {};

/**
 * 所有弹窗共用的外壳：一层半透明底，中间放面板。
 *
 * 进场时底色淡入、面板从略小略低的位置浮上来；关闭时反过来，放完再卸掉。
 * 面板就是 children 本身，样式各弹窗自己定。
 *
 * open 为假时（或外层 Leave 正在退场时）按最后一次的内容画完退场。
 *
 * 盖住整个窗口的弹窗挂到 body 上：页面切换时页面层带着变换，弹窗留在页面里会被困在
 * 页面那一层，底栏的分段控件之类就会画到弹窗上面。
 *
 * 网页端手机布局（isLan 且宽小于 768px）下自动适配为 BottomSheet，桌面软件保持原样。
 */
export function Modal({
  open = true,
  onBackdrop,
  z = 100,
  contained = false,
  label,
  children,
}: {
  open?: boolean;
  /** 点底色时做什么。不传就是点了不关。 */
  onBackdrop?: () => void;
  z?: number;
  /** 盖住所在容器而不是整个窗口（开机引导那几层）。 */
  contained?: boolean;
  /** 手机端底部面板的读屏标题。 */
  label?: string;
  children?: ReactNode;
}) {
  const outerLeaving = useLeaving();
  const active = usePageActive();
  const layout = useLanLayout();
  const show = open && !outerLeaving && active;
  const { mounted, leaving } = useExit(show);
  const last = useRef<ReactNode>(null);
  if (show) last.current = children;

  if (layout.isPhone) {
    return (
      <BottomSheet
        open={show}
        onClose={onBackdrop ?? NOOP}
        locked={!onBackdrop}
        label={label || t("ui.common.more")}
      >
        <div className="lan-sheet-content">{show ? children : last.current}</div>
      </BottomSheet>
    );
  }

  if (!mounted) return null;
  const layer = (
    <div
      data-leaving={leaving || undefined}
      inert={leaving}
      className={`modal-scrim ${contained ? "absolute" : "fixed"} inset-0 grid place-items-center p-6 bg-[color-mix(in_srgb,var(--ink)_28%,transparent)]`}
      style={{ zIndex: z }}
      onClick={leaving ? undefined : onBackdrop}
    >
      {show ? children : last.current}
    </div>
  );
  return contained ? layer : createPortal(layer, document.body);
}
