import { readDiagnostic } from "../lib/diagnostics";
import { useErrorNoticeEffect } from "./ErrorNote";
import { useEffect, useMemo, useState } from "react";
import { invoke } from "../lib/invoke";
import { Btn, Warn } from "./ui";
import { categoriesOf, groupOf, type Category } from "../lib/extraGroups";
import { Pager } from "./Pager";
import { SegmentControl } from "./SegmentControl";
import { CatalogTransition } from "./CatalogTransition";
import { ResourceDownloadRow } from "trm-ui";
import { askConfirm } from "trm-ui/fabric";
import { t } from "../i18n/t";
import {
  localizedTextValue,
} from "../lib/voiceDisplay";
import {
  getAssetsStatus,
  type AssetsStatus,
} from "../lib/downloadModels";
import {
  cancelEngineCoreDownload,
  cancelExtraDownload,
  startEngineCoreDownload,
  startExtraDownload,
  useExtraJobs,
  type ExtraProgress,
} from "../lib/extraJobs";
import { useI18n } from "../i18n";
import { Modal } from "./Modal";
import { joinClauses } from "../lib/text";
import { VulkanResourceAction } from "./VulkanResourceAction";

export type ExtraGroup = Category;

type Item = {
  key: string;
  label: string;
  dest: string;
  group?: ExtraGroup | string;
  recommended?: boolean;
  order?: number;
  notes?: string;
  label_i18n?: Record<string, string>;
  notes_i18n?: Record<string, string>;
  size_bytes: number;
  files: string[];
  installed: boolean;
};

type List = {
  available?: boolean;
  items?: Item[];
  busy?: boolean;
};

/** 打开下载弹窗时预选哪一类；弹窗内仍可切换。 */
export type ExtrasFilter = "all" | "train" | ExtraGroup;

/** 单页条数。和社区页更新日志一样固定 5，不做无限滚。 */
const PER_PAGE = 5;



function mb(n: number) {
  if (!n) return "";
  return n >= 1024 * 1024 * 1024
    ? `${(n / 1024 / 1024 / 1024).toFixed(1)} GB`
    : `${Math.round(n / 1024 / 1024)} MB`;
}

function categoryLabel(cat: Category): string {
  return cat === "separate" ? t("s.8fd038283b") : cat === "synth" ? t("extras.engineTitle") : t("s.extraCatOther");
}

/** Prefer the locale pack, then the catalog's locale map, then its primary value. */
function extraLabel(it: Item): string {
  const localized = t(`extras.items.${it.key}.label`);
  if (localized && !localized.startsWith("extras.items.")) return localized;
  return localizedTextValue(it.label_i18n) || it.label || it.key;
}

function extraNotes(it: Item): string {
  const localized = t(`extras.items.${it.key}.notes`);
  if (localized && !localized.startsWith("extras.items.")) return localized;
  return localizedTextValue(it.notes_i18n) || (it.notes || "").trim();
}

/**
 * 资源下载：基础模型与清单提供的可选模型。
 *
 * 布局对齐社区页「社区音色」：顶部分段切换清单中的分类，
 * 列表分页每页 5 条。浏览和下载与引擎资源的安装状态无关。
 *
 * 这里只有内容，没有弹窗那层壳。两个地方用它：
 *
 * * 社区页「下载模型」区块 —— 主窗口里这是唯一的入口，直接铺在页面上；
 * * 工具窗口不再就地弹这个框：点下载一律把主窗口拉到社区页对应分类。
 */
export function ExtrasPanel({
  onClose,
  filter = "all",
  title,
  reason,
  onBusyChange,
  reloadToken = 0,
}: {
  /** 给了才画「关闭」按钮。嵌在页面里时没有可关的东西。 */
  onClose?: () => void;
  filter?: ExtrasFilter;
  /** 给了才画标题。嵌在 Block 里时标题由 Block 出，这里再写一遍就重了。 */
  title?: string;
  /** 从工具入口跳转时的说明（缺引擎资源等）。 */
  reason?: string;
  /** 正在下载时告诉外面的弹窗别让点空白关掉。 */
  onBusyChange?: (busy: boolean) => void;
  reloadToken?: number;
}) {
  useI18n();
  const jobs = useExtraJobs();
  const { busyKeys, coreBusy, progByKey, coreProg, vulkanBusy } = jobs;
  const coreCancelling = jobs.jobs.some((job) => job.id === "core" && job.phase === "cancelling");
  const [list, setList] = useState<List | null>(null);
  const [assets, setAssets] = useState<AssetsStatus | null>(null);
  const [msg, setMsg] = useState("");
  const [removeKey, setRemoveKey] = useState("");
  const [category, setCategory] = useState<Category>(
    filter === "train" || filter === "all" ? "synth" : filter,
  );
  const [page, setPage] = useState(0);
  const errText = readDiagnostic(msg) ? msg : (!msg && jobs.hasError ? jobs.msg : "");
  const infoText = errText ? "" : (msg || jobs.msg);
  useErrorNoticeEffect(errText, { key: "extras-download", feature: "download" });

  /** null = 还在查；false = 缺引擎资源；true = 已就绪 */
  const engineReady: boolean | null =
    assets == null ? null : Boolean(assets.engine_core_ready);

  const load = async () => {
    setMsg("");
    try {
      const [a, l] = await Promise.all([
        getAssetsStatus(),
        invoke<List>("extra_list"),
      ]);
      setAssets(a);
      setList(l);
    } catch (e) {
      setList({ available: false, items: [] });
      setMsg(String(e));
    }
  };

  useEffect(() => {
    setList(null);
    setAssets(null);
    setPage(0);
    setCategory(filter === "train" || filter === "all" ? "synth" : filter);
    void load();
    // `load` 每次渲染都是新函数，列进依赖会变成「渲染一次拉一次清单」。
    // 这个 effect 要的是「挂载时拉一次，filter 变了再拉一次」。
  }, [filter, reloadToken]);

  useEffect(() => {
    if (jobs.generation === 0) return;
    void load();
  }, [jobs.generation]);

  const categories = useMemo(() => ["synth" as const, ...categoriesOf(list?.items || []).filter(c => c !== "synth")], [list]);
  useEffect(() => {
    if (categories.length && !categories.includes(category)) {
      setCategory(categories[0]);
      setPage(0);
    }
  }, [categories, category]);

  const filtered = useMemo(() => {
    const all = list?.items || [];
    return all.filter((i) => groupOf(i) === category);
  }, [list, category]);

  const totalPages = Math.max(1, Math.ceil(filtered.length / PER_PAGE) || 1);
  const pageClamped = Math.min(page, totalPages - 1);
  const pageItems = filtered.slice(
    pageClamped * PER_PAGE,
    pageClamped * PER_PAGE + PER_PAGE,
  );

  const downloadEngineCore = () => {
    startEngineCoreDownload(t("extras.engineTitle"));
  };

  const start = (it: Item) => {
    startExtraDownload(it.key, extraLabel(it));
  };

  /**
   * 卸载一条已装好的资源。
   *
   * 删之前必须问一句：这是几百 MB 到 1.5 GB 的东西，重下一次是几分钟起步，
   * 点错一下的代价太大。确认框里把体积写出来，别让用户去猜删的是什么。
   */
  const remove = async (it: Item) => {
    if (removeKey || busyKeys[it.key]) return;
    const ok = await askConfirm(
      t("s.extraRemoveConfirm", {
        v0: extraLabel(it),
        v1: mb(it.size_bytes) || t("s.2b9d013177"),
      }),
    );
    if (!ok) return;
    setRemoveKey(it.key);
    setMsg("");
    try {
      const r = await invoke<{ freed_bytes?: number }>("extra_remove", {
        key: it.key,
      });
      // 先刷新列表再报结果：`load` 开头会把 msg 清空，反过来写这句就白写了。
      await load();
      setMsg(t("s.extraRemoveDone", { v0: mb(r?.freed_bytes || 0) || "0 MB" }));
    } catch (e) {
      setMsg(String(e));
    } finally {
      setRemoveKey("");
    }
  };

  const downloading = Object.keys(busyKeys);
  const corePct =
    coreProg?.percent != null
      ? Math.min(100, Math.max(0, Number(coreProg.percent)))
      : coreProg?.total
        ? Math.round(((coreProg.done ?? 0) / Math.max(coreProg.total, 1)) * 100)
        : 0;

  const emptyHint =
    list?.available === false
      ? t("s.122abe360d")
      : category === "separate" ? t("s.7e9782377b") : category === "synth" ? t("extras.synthEmpty") : t("s.extraEmptyOther");

  const coreMissing = engineReady === false;
  const anyBusy = downloading.length > 0 || !!removeKey || coreBusy || vulkanBusy;
  useEffect(() => {
    onBusyChange?.(anyBusy);
  }, [anyBusy, onBusyChange]);

  return (
    <>
        <div className="flex flex-wrap items-start justify-between gap-3 mb-3">
          {title ? (
            <h3 className="m-0 text-[16px] font-semibold">{title}</h3>
          ) : null}
          {categories.length > 1 ? <SegmentControl<Category>
            className={title ? "" : "ml-auto"}
            value={category}
            onChange={(v) => {
              setCategory(v);
              setPage(0);
            }}
            options={categories.map((id) => ({ id, label: categoryLabel(id) }))}
          /> : null}
        </div>

        {reason ? (
          <Warn className="mb-3">{reason}</Warn>
        ) : null}

        {/* Required base models and their downloadable package sizes. */}
        {category === "synth" ? (
        <div
          className={[
            "mb-4 rounded-[var(--rs)] px-3.5 py-3",
            coreMissing
              ? "bg-[color-mix(in_srgb,var(--accent)_8%,transparent)] shadow-[inset_0_0_0_1px_color-mix(in_srgb,var(--accent)_28%,transparent)]"
              : "bg-[color-mix(in_srgb,var(--ink)_4%,transparent)]",
          ].join(" ")}
        >
          <div className="flex items-start gap-3 flex-wrap">
            <div className="min-w-0 flex-1">
              <div className="text-[13px] font-semibold">
                {t("extras.engineTitle")}
                {engineReady === false ? (
                  <span className="ml-2 text-[12.5px] font-normal text-[var(--accent-text)]">{t("s.f9cbb1e0c6")}</span>
                ) : engineReady === null ? (
                  <span className="ml-2 text-[12.5px] font-normal text-[var(--meta)]">{t("s.5fc65af5b3")}</span>
                ) : null}
              </div>
              <p className="m-0 mt-1 text-[12.5px] text-[var(--help)] leading-relaxed">
                {t("extras.engineDesc")}

              </p>
              {assets?.engine_core_packs?.length ? (
                <ul className="m-0 mt-2 p-0 list-none flex flex-wrap gap-x-5 gap-y-1 text-[12.5px] text-[var(--ink-muted)]">
                  {assets.engine_core_packs.map(pack => {
                    const key = `extras.baseModels.${pack.name.replace(/\.zip$/, "")}`;
                    const label = t(key);
                    return <li key={pack.name}>{pack.size_bytes ? t("extras.modelSize", { name: label === key ? pack.name : label, size: mb(pack.size_bytes) }) : label === key ? pack.name : label}</li>;
                  })}
                </ul>
              ) : null}
              {coreBusy && coreProg ? (
                <div className="mt-2">
                  <div className="h-1 w-full overflow-hidden rounded bg-[color-mix(in_srgb,var(--ink)_10%,transparent)]">
                    <div
                      className="h-full bg-[var(--accent)] transition-[width] duration-200"
                      style={{ width: `${corePct}%` }}
                    />
                  </div>
                  <p className="m-0 mt-1.5 text-[12.5px] text-[var(--meta)]">
                    {joinClauses([
                      coreProg.message || t("s.65188d08a2"),
                      coreProg.speed_label && t("s.metaSpeed", { v0: coreProg.speed_label }),
                      corePct > 0 && t("s.metaProgress", { v0: String(Math.round(corePct)) }),
                    ])}
                  </p>
                </div>
              ) : null}
            </div>
            {engineReady === false ? (
              coreBusy ? (
                <Btn className="shrink-0" disabled={coreCancelling} onClick={cancelEngineCoreDownload}>
                  {t("synth.cancel")}
                </Btn>
              ) : (
                <Btn primary className="shrink-0" onClick={() => void downloadEngineCore()}>
                  {t("s.cbf7f4dada")}
                </Btn>
              )
            ) : engineReady === true ? (
              <span className="shrink-0 text-[13px] text-[var(--ink-muted)] px-2 py-1">{t("s.eb88ff57c9")}</span>
            ) : null}
          </div>
        </div>
        ) : null}

        {category === "synth" && typeof assets?.gsv_cpp_ready === "boolean" ? (
          <div className="mb-4 rounded-[var(--rs)] bg-[color-mix(in_srgb,var(--ink)_4%,transparent)] px-3.5 py-3">
            <div className="flex flex-wrap items-start gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-[13px] font-semibold">{t("synth.vulkanResources")}</div>
                <p className="m-0 mt-1 text-[12.5px] leading-relaxed text-[var(--help)]">
                  {joinClauses([t("synth.vulkanResourcesNote"), mb(assets.gsv_cpp_size_bytes ?? 0)])}
                </p>
              </div>
              {assets.gsv_cpp_ready ? (
                <span className="shrink-0 px-2 py-1 text-[13px] text-[var(--ink-muted)]">{t("s.eb88ff57c9")}</span>
              ) : (
                <VulkanResourceAction jobs={jobs} disabled={!!removeKey} />
              )}
            </div>
          </div>
        ) : null}

        <CatalogTransition scope={category} page={pageClamped + 1} order={categories}>
          {list === null ? (
            <div className="flex items-center">
              <p className="m-0 py-4 text-[13px] text-[var(--meta)]">{t("s.cd178d24a2")}</p>
            </div>
          ) : filtered.length === 0 ? (
            <div className="flex items-center">
              <p className="m-0 py-4 text-[13px] text-[var(--ink-muted)]">{emptyHint}</p>
            </div>
          ) : (
            <div className="flex flex-col">
              <div className="flex-1">
                {pageItems.map((it) => (
                  <ItemRow
                    key={it.key}
                    it={it}
                    busy={!!busyKeys[it.key]}
                    progress={progByKey[it.key]}
                    removeKey={removeKey}
                    cancelling={jobs.jobs.some((job) => job.id === `extra:${it.key}` && job.phase === "cancelling")}
                    onStart={start}
                    onCancel={cancelExtraDownload}
                    onRemove={remove}
                  />
                ))}
              </div>
            </div>
          )}

        </CatalogTransition>
        {list && filtered.length > 0 ? <>
            {totalPages > 1 ? (
              <Pager className="pt-4 pb-1" page={pageClamped + 1} pages={totalPages} onChange={(value) => setPage(value - 1)} />
            ) : (
              <p className="m-0 pt-3 text-[12.5px] text-[var(--meta)] text-center tabular-nums">
                {t("extras.countItems", { n: filtered.length })}
              </p>
            )}
        </> : null}

        {infoText ? (
          <p className="m-0 mt-3 text-[12.5px] text-[var(--ink-muted)] break-all leading-relaxed whitespace-pre-wrap">{infoText}</p>
        ) : null}

        {onClose ? (
          <div className="mt-5 flex justify-end gap-2.5">
            <Btn onClick={onClose} disabled={!!removeKey}>{t("s.6c14bd7f6f")}</Btn>
          </div>
        ) : null}
    </>
  );
}

/**
 * 弹窗形态。只剩工具窗口在用 —— 主窗口那份已经搬进社区页了。
 *
 * 下载中不许点空白关掉：那一下会把面板卸载，下载虽然还在后台跑，但进度条
 * 没了，用户会以为自己把它取消了。
 */
export function ExtrasDialog({
  open,
  onClose,
  filter = "all",
  title,
  reason,
}: {
  open: boolean;
  onClose: () => void;
  filter?: ExtrasFilter;
  title?: string;
  reason?: string;
}) {
  const [busy, setBusy] = useState(false);
  if (!open) return <Modal open={false} />;
  return (
    <Modal z={80} onBackdrop={busy ? undefined : onClose}>
      {/*
        内层要 min-h-0 + overflow-y-auto。
        外面给了 max-h，里面的 flex 子项却默认 min-height:auto —— 不肯缩到
        内容以下。窗口一矮（工具窗只有 540–780px），列表就把底部那排关闭/取消
        按钮顶出可视区，而且整块都滚不动：用户想关掉，点到的是下载按钮。
      */}
      <div
        className="flex max-h-[min(88vh,720px)] min-h-0 w-full max-w-[min(920px,96vw)] flex-col overflow-y-auto rounded-[var(--r)] bg-[var(--surface)] p-6 shadow-[0_20px_60px_rgba(0,0,0,0.22)]"
        onClick={(e) => e.stopPropagation()}
      >
        <ExtrasPanel
          onClose={onClose}
          filter={filter}
          title={title || t("s.1252c81119")}
          reason={reason}
          onBusyChange={setBusy}
        />
      </div>
    </Modal>
  );
}

function ItemRow({
  it,
  busy,
  progress,
  removeKey,
  cancelling,
  onStart,
  onCancel,
  onRemove,
}: {
  it: Item;
  busy: boolean;
  progress?: ExtraProgress;
  removeKey: string;
  cancelling: boolean;
  onStart: (it: Item) => void;
  onCancel: (key: string) => void;
  onRemove: (it: Item) => void;
}) {
  return (
    <ResourceDownloadRow
      title={extraLabel(it)}
      description={extraNotes(it)}
      detail={joinClauses([
        mb(it.size_bytes),
        !!it.files?.length && t("s.8e7dddc185", { v0: it.files.length }),
      ])}
      recommended={it.recommended}
      installed={it.installed}
      downloading={busy}
      removing={removeKey === it.key}
      disabled={!!removeKey}
      progress={progress}
      cancelling={cancelling}
      onCancel={() => onCancel(it.key)}
      onDownload={() => void onStart(it)}
      onRemove={() => void onRemove(it)}
    />
  );
}
