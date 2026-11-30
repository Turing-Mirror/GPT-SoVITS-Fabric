/** Download state survives page unmounts; each resource owns its own job. */
import { useEffect, useState } from "react";
import { invoke, invokeFor } from "./invoke";
import { errorWithTitle, isCancelled } from "./diagnostics";
import { listen } from "@tauri-apps/api/event";
import { t } from "../i18n/t";

export type ExtraProgress = {
  diagnostic?: import("./diagnostics").Diagnostic;
  key: string;
  phase: "run" | "done" | "error" | "cancelled";
  done?: number;
  total?: number;
  message?: string;
};

export type CoreProgress = {
  phase?: string;
  done?: number;
  total?: number;
  percent?: number;
  message?: string;
  speed_label?: string;
};

export type DownloadJob = {
  id: string;
  kind: "extra" | "core" | "vulkan";
  key?: string;
  label: string;
  phase: "run" | "cancelling" | "done" | "error" | "cancelled";
  done?: number;
  total?: number;
  percent?: number;
  message?: string;
  error?: string;
  startedAt: number;
};

export type ExtraJobsSnap = {
  jobs: DownloadJob[];
  busyKeys: Record<string, true>;
  coreBusy: boolean;
  progByKey: Record<string, ExtraProgress>;
  coreProg: CoreProgress | null;
  vulkanBusy: boolean;
  vulkanCancelling: boolean;
  vulkanProgress: CoreProgress | null;
  vulkanError: string;
  msg: string;
  hasError: boolean;
  generation: number;
};

function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

const jobs = new Map<string, DownloadJob>();
const attempts = new Map<string, DownloadJob>();
let progByKey: Record<string, ExtraProgress> = {};
let coreProg: CoreProgress | null = null;
let vulkanProgress: CoreProgress | null = null;
let msg = "";
let generation = 0;
let listening = false;
const listeners = new Set<() => void>();

function active(job?: DownloadJob): boolean {
  return job?.phase === "run" || job?.phase === "cancelling";
}

function snap(): ExtraJobsSnap {
  const ordered = [...jobs.values()].sort((a, b) => a.startedAt - b.startedAt);
  const busyKeys: Record<string, true> = {};
  for (const job of ordered) {
    if (job.kind === "extra" && job.key && active(job)) busyKeys[job.key] = true;
  }
  const errors = ordered.filter(job => job.error);
  return {
    jobs: ordered, busyKeys, coreBusy: active(jobs.get("core")), progByKey, coreProg,
    vulkanBusy: active(jobs.get("vulkan")), vulkanCancelling: jobs.get("vulkan")?.phase === "cancelling",
    vulkanProgress, vulkanError: jobs.get("vulkan")?.error ?? "",
    msg: errors[errors.length - 1]?.error || msg, hasError: errors.length > 0, generation,
  };
}

function emit(): void {
  for (const fn of listeners) fn();
}

function progress(id: string, p: CoreProgress): void {
  const job = jobs.get(id);
  if (!active(job)) return;
  const percent = p.percent ?? (p.done != null && p.total != null && p.total > 0 ? p.done / p.total * 100 : undefined);
  jobs.set(id, {
    ...job!, done: p.done, total: p.total, message: p.message,
    percent: percent != null && Number.isFinite(percent) ? Math.min(100, Math.max(0, percent)) : undefined,
  });
}

function ensureListen(): void {
  if (listening || !isTauri()) return;
  listening = true;
  void listen<ExtraProgress>("extra-progress", (ev) => {
    const p = ev.payload;
    if (!p?.key || !active(jobs.get(`extra:${p.key}`))) return;
    progByKey = { ...progByKey, [p.key]: p };
    progress(`extra:${p.key}`, p);
    if (p.phase === "error" && !isCancelled(p.diagnostic)) {
      const job = jobs.get(`extra:${p.key}`)!;
      jobs.set(job.id, {
        ...job,
        error: p.diagnostic ? JSON.stringify(p.diagnostic) : p.message || errorWithTitle(t("s.e0dab22b1a"), "s.e0dab22b1a", "download"),
      });
    }
    emit();
  }).catch(() => { listening = false; });
  void listen<CoreProgress>("provision-progress", (ev) => {
    if (ev.payload?.phase === "gsv-cpp" && active(jobs.get("vulkan"))) {
      vulkanProgress = ev.payload;
      progress("vulkan", ev.payload);
    } else if (String(ev.payload?.phase || "").includes("engine") && active(jobs.get("core"))) {
      coreProg = ev.payload;
      progress("core", ev.payload);
    } else return;
    emit();
  }).catch(() => undefined);
}

function begin(id: string, kind: DownloadJob["kind"], label: string, key?: string): DownloadJob | null {
  if (active(jobs.get(id))) return null;
  ensureListen();
  const job: DownloadJob = { id, kind, key, label, phase: "run", done: 0, startedAt: Date.now() };
  jobs.set(id, job);
  attempts.set(id, job);
  msg = "";
  return job;
}

type DownloadResult = { ok?: boolean; cancelled?: boolean } | undefined;

async function run(job: DownloadJob, work: Promise<DownloadResult>, successMessage: string): Promise<void> {
  let phase: DownloadJob["phase"] = "done";
  let error: string | undefined;
  try {
    const result = await work;
    if (result?.cancelled) phase = "cancelled";
    else generation += 1;
  } catch (e) {
    if (isCancelled(e)) phase = "cancelled";
    else { phase = "error"; error = String(e); }
  }
  const current = jobs.get(job.id)!;
  const message = phase === "done" ? successMessage : phase === "cancelled" ? t("s.a5ffdc95ee") : current.message;
  jobs.set(job.id, {
    ...current, phase, error, message,
    percent: phase === "done" ? 100 : current.percent,
  });
  if (job.kind === "extra") {
    progByKey = { ...progByKey, [job.key!]: { ...progByKey[job.key!], phase, message } };
  }
  if (job.kind === "core" && phase === "done") coreProg = null;
  if (job.kind === "vulkan") vulkanProgress = null;
  if (job.kind !== "vulkan" || phase !== "done") msg = error || message || "";
  emit();
}

export function startExtraDownload(key: string, label?: string): void {
  const job = begin(`extra:${key}`, "extra", label ?? t("s.1252c81119"), key);
  if (!job) return;
  progByKey = { ...progByKey, [key]: { key, phase: "run", done: 0 } };
  emit();
  void run(job, invoke<DownloadResult>("extra_download", { key }), t("s.4bbcf94739"));
}

export function startEngineCoreDownload(label?: string): void {
  const job = begin("core", "core", label ?? t("s.provCoreGet"));
  if (!job) return;
  coreProg = { phase: "engine-core", done: 0, total: 1, percent: 0, message: t("s.c7ea0cf156") };
  progress(job.id, coreProg);
  emit();
  void run(job, invokeFor<DownloadResult>("download", "assets_ensure_engine_core"), t("s.33dadd8dd6"));
}

// Keep the existing zero-argument onClick handler compatible as well as labels.
export function startVulkanDownload(): void;
export function startVulkanDownload(label?: string): void;
export function startVulkanDownload(label?: string): void {
  if (!isTauri()) return;
  const job = begin("vulkan", "vulkan", typeof label === "string" ? label : t("synth.vulkanDownload"));
  if (!job) return;
  vulkanProgress = null;
  emit();
  void run(job, invokeFor<DownloadResult>("download", "assets_ensure_gsv_cpp"), t("s.4bbcf94739"));
}

function cancelJob(id: string, command: string, args?: { key: string }): void {
  const job = jobs.get(id);
  if (job?.phase !== "run") return;
  const attempt = attempts.get(id);
  jobs.set(id, { ...job, phase: "cancelling" });
  emit();
  void invokeFor("download", command, args).catch((e) => {
    const current = jobs.get(id);
    // A late cancel-command failure must not change a completed/retried job.
    if (current?.phase !== "cancelling" || attempts.get(id) !== attempt) return;
    jobs.set(id, { ...current, phase: "run", error: String(e) });
    emit();
  });
}

export function cancelExtraDownload(key: string): void {
  cancelJob(`extra:${key}`, "extra_cancel", { key });
}

export function cancelEngineCoreDownload(): void {
  cancelJob("core", "assets_cancel_engine_core");
}

export function cancelVulkanDownload(): void {
  cancelJob("vulkan", "assets_cancel_gsv_cpp");
}

export function dismissJob(id: string): void {
  const job = jobs.get(id);
  if (!job || active(job)) return;
  jobs.delete(id);
  attempts.delete(id);
  if (job.kind === "extra") {
    const next = { ...progByKey };
    delete next[job.key!];
    progByKey = next;
  }
  if (job.kind === "core") coreProg = null;
  if (job.kind === "vulkan") vulkanProgress = null;
  msg = "";
  emit();
}

export function dismissFinished(): void {
  for (const job of jobs.values()) if (!active(job)) dismissJob(job.id);
}

export function subscribeExtraJobs(fn: () => void): () => void {
  ensureListen();
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}

export function useExtraJobs(): ExtraJobsSnap {
  const [s, setS] = useState(snap);
  useEffect(() => subscribeExtraJobs(() => setS(snap())), []);
  return s;
}
