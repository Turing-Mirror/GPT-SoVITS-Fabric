import { Suspense, useCallback, useEffect, type ReactNode } from "react";
import { PAGE_IDS, navDirection, type PageId } from "../lib/nav";
import { useLanLayout } from "../lib/layout";
import { PageHost as SlideHost } from "../trm";
import { PageLoading } from "./PageLoading";
import { noteMount, noteUnmount } from "trm-ui/fabric";

type Props = {
  page: PageId;
  children: (id: PageId) => ReactNode;
};

const nav = { direction: navDirection };
/**
 * 每一页离开后都留着输入、筛选和滚动位置。
 * 社区页照常运行。其余的页停掉监听和轮询，回来时重新读取。
 */
const keep = (id: PageId) => (id === "community" ? true : "paused");

/**
 * 按导航顺序整页推移，动效由 TRM UI 的 PageHost 提供：
 * 新旧两页首尾相接一起平移，中途改主意时从当前位置接着走。
 * 其余的页在空闲时提前搭好，第一次进入没有搭建的停顿。
 */
export function PageHost({ page, children }: Props) {
  const layout = useLanLayout();
  const paneClassName = useCallback(
    (id: PageId) => (id === "home" && !layout.isPhone ? "overflow-hidden" : "overflow-y-auto"),
    [layout.isPhone],
  );
  return (
    <SlideHost nav={nav} page={page} keep={keep} warm={PAGE_IDS} paneClassName={paneClassName}>
      {(id) => (
        <Ledger id={id}>
          <Suspense fallback={<PageLoading />}>{children(id)}</Suspense>
        </Ledger>
      )}
    </SlideHost>
  );
}

/** 页面副作用的启停次数记进生命周期台账，供「切页 100 次不留净增长」验收。 */
function Ledger({ id, children }: { id: PageId; children: ReactNode }) {
  useEffect(() => {
    noteMount(`page:${id}`);
    return () => noteUnmount(`page:${id}`);
  }, [id]);
  return <>{children}</>;
}
