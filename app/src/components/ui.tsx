/** 组件实现在 TRM UI（vendor: ../trm）。产品侧只经这里引用，换实现时页面不用改。 */
import type { ComponentProps, ReactNode } from "react";
import { Btn as TrmBtn, PagePad as TrmPagePad } from "../trm";
import { useLanLayout } from "../lib/layout";

export { Warn, PageHead, Block, Group, ListItem, HelpMark, type AccordionItem, AccordionGroup } from "../trm";

export function Btn({ className = "", ...props }: ComponentProps<typeof TrmBtn>) {
  return <TrmBtn {...props} className={className ? `lan-btn ${className}` : "lan-btn"} />;
}

/**
 * 页面内边距。`fill` 同 RVC Fabric 的音频页：宽度够时整页卡死成面板高度，
 * 各栏在自己内部滚动；窄窗口退回普通的整页滚动。
 */
export function PagePad({ children, fill = false, width = "full" }: { children: ReactNode; fill?: boolean; width?: "full" | "wide" | "read" }) {
  const layout = useLanLayout();
  if (!fill) return <TrmPagePad width={width}>{children}</TrmPagePad>;
  if (layout.isCompact) {
    return (
      <div className="px-4 md:px-[22px] pb-[26px] flex flex-col [container-type:inline-size]">
        {children}
      </div>
    );
  }
  return (
    <div className="px-[30px] max-[1020px]:px-[22px] max-[720px]:px-4 pb-[26px] min-[900px]:pb-0 min-[900px]:h-full flex flex-col [container-type:inline-size]">
      {children}
    </div>
  );
}
