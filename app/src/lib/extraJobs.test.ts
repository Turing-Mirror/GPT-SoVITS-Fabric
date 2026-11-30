// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
const bridge = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: bridge.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: bridge.listen }));
import {
  cancelEngineCoreDownload, cancelExtraDownload, cancelVulkanDownload, dismissFinished, dismissJob,
  startEngineCoreDownload, startExtraDownload, startVulkanDownload, useExtraJobs,
  type CoreProgress, type ExtraProgress,
} from "./extraJobs";
import { unknownDiagnostic } from "./diagnostics";

type Result = { ok?: boolean; cancelled?: boolean } | undefined;
type Pending = { resolve: (value?: Result) => void; reject: (error: unknown) => void };
const pending = new Map<string, Pending>();
let extraEvent: (event: { payload: ExtraProgress }) => void;
let provisionEvent: (event: { payload: CoreProgress }) => void;
let current: ReturnType<typeof useExtraJobs>;
let host: HTMLDivElement;
let root: Root;

bridge.listen.mockImplementation(async (name, callback) => {
  if (name === "extra-progress") extraEvent = callback;
  if (name === "provision-progress") provisionEvent = callback;
  return () => {};
});

function Harness() { current = useExtraJobs(); return null; }
function take(id: string): Pending {
  const job = pending.get(id);
  if (!job) throw new Error(`No pending job: ${id}`);
  pending.delete(id);
  return job;
}
function cancelled() {
  return { ...unknownDiagnostic("cancelled", "download"), code: "diag.cancelled", source_code: "cancelled" };
}

beforeEach(async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  Object.assign(window, { __TAURI_INTERNALS__: {} });
  bridge.invoke.mockReset();
  bridge.invoke.mockImplementation((command: string, args?: { key?: string }) => {
    const id = command === "extra_download" ? `extra:${args?.key}`
      : command === "assets_ensure_engine_core" ? "core"
      : command === "assets_ensure_gsv_cpp" ? "vulkan" : null;
    if (!id) return Promise.resolve();
    return new Promise<Result>((resolve, reject) => pending.set(id, { resolve, reject }));
  });
  host = document.createElement("div");
  root = createRoot(host);
  await act(async () => root.render(createElement(Harness)));
});

afterEach(async () => {
  await act(async () => {
    for (const job of pending.values()) job.resolve({ cancelled: true });
    pending.clear();
  });
  await act(async () => dismissFinished());
  await act(async () => root.unmount());
  vi.restoreAllMocks();
});

it("runs two different extras together, ignores duplicates and preserves jobs across remounts", async () => {
  const generation = current.generation;
  await act(async () => {
    startExtraDownload("v5", "V5 models");
    startExtraDownload("separation", "Separation models");
    startExtraDownload("v5", "Duplicate");
  });
  expect(bridge.invoke).toHaveBeenCalledTimes(2);
  expect(current.busyKeys).toEqual({ v5: true, separation: true });
  expect(current.jobs.map(job => job.label)).toEqual(["V5 models", "Separation models"]);
  expect(current.jobs[0].startedAt).toBeLessThanOrEqual(current.jobs[1].startedAt);
  await act(async () => {
    extraEvent({ payload: { key: "v5", phase: "run", done: 40, total: 100 } });
    extraEvent({ payload: { key: "separation", phase: "run", done: 10, total: 50 } });
  });
  await act(async () => root.unmount());
  root = createRoot(host);
  await act(async () => root.render(createElement(Harness)));
  expect(current.progByKey.v5.done).toBe(40);
  expect(current.jobs.map(job => job.percent)).toEqual([40, 20]);
  await act(async () => take("extra:v5").resolve({ ok: true }));
  expect(current.busyKeys).toEqual({ separation: true });
  expect(current.jobs.map(job => job.phase)).toEqual(["done", "run"]);
  expect(current.generation).toBe(generation + 1);
  await act(async () => take("extra:separation").resolve({ ok: true }));
  expect(current.jobs).toHaveLength(2);
  expect(current.generation).toBe(generation + 2);
  expect(current.msg).toBeTruthy();
});

it("cancels only the selected extra and does not report cancellation as an error", async () => {
  const generation = current.generation;
  await act(async () => { startExtraDownload("a"); startExtraDownload("b"); });
  await act(async () => { cancelExtraDownload("a"); cancelExtraDownload("a"); });
  expect(bridge.invoke.mock.calls.filter(([name]) => name === "extra_cancel")).toEqual([["extra_cancel", { key: "a" }]]);
  expect(current.jobs.map(job => job.phase)).toEqual(["cancelling", "run"]);
  await act(async () => extraEvent({ payload: { key: "a", phase: "run", done: 9, total: 10 } }));
  expect(current.jobs[0].phase).toBe("cancelling");
  await act(async () => extraEvent({ payload: { key: "a", phase: "cancelled", message: "Cancelled" } }));
  await act(async () => take("extra:a").reject({ diagnostic: cancelled() }));
  expect(current.busyKeys).toEqual({ b: true });
  expect(current.jobs[0].phase).toBe("cancelled");
  expect(current.jobs[0].error).toBeUndefined();
  expect(current.hasError).toBe(false);
  expect(current.generation).toBe(generation);
  await act(async () => take("extra:b").resolve({ ok: true }));
  expect(current.generation).toBe(generation + 1);
});

it("runs core, Vulkan and extras together with independent progress and cancellation", async () => {
  const generation = current.generation;
  await act(async () => {
    startEngineCoreDownload("Engine");
    startVulkanDownload("Vulkan");
    startExtraDownload("separation", "Separation");
    startEngineCoreDownload();
    startVulkanDownload();
  });
  expect(bridge.invoke).toHaveBeenCalledTimes(3);
  expect(current.coreBusy && current.vulkanBusy && current.busyKeys.separation).toBeTruthy();
  await act(async () => {
    provisionEvent({ payload: { phase: "engine-core", done: 12, total: 20, message: "Core" } });
    provisionEvent({ payload: { phase: "gsv-cpp", done: 25, total: 100, percent: 25, message: "Vulkan" } });
  });
  expect(current.coreProg?.message).toBe("Core");
  expect(current.vulkanProgress?.message).toBe("Vulkan");
  expect(current.jobs.map(job => job.percent)).toEqual([60, 25, undefined]);
  await act(async () => cancelEngineCoreDownload());
  expect(bridge.invoke).toHaveBeenCalledWith("assets_cancel_engine_core", undefined);
  expect(current.jobs[0].phase).toBe("cancelling");
  expect(current.vulkanCancelling).toBe(false);
  await act(async () => take("core").reject({ diagnostic: cancelled() }));
  expect(current.coreBusy).toBe(false);
  expect(current.vulkanBusy).toBe(true);
  await act(async () => cancelVulkanDownload());
  expect(current.vulkanCancelling).toBe(true);
  expect(bridge.invoke).toHaveBeenCalledWith("assets_cancel_gsv_cpp", undefined);
  await act(async () => take("vulkan").resolve({ ok: false, cancelled: true }));
  expect(current.vulkanBusy).toBe(false);
  expect(current.vulkanCancelling).toBe(false);
  expect(current.vulkanProgress).toBeNull();
  expect(current.vulkanError).toBe("");
  expect(current.hasError).toBe(false);
  expect(current.jobs.slice(0, 2).map(job => job.phase)).toEqual(["cancelled", "cancelled"]);
  expect(current.generation).toBe(generation);
  await act(async () => take("extra:separation").resolve({ ok: true }));
});

it("keeps errors until dismissed, and dismisses only finished jobs", async () => {
  await act(async () => { startExtraDownload("failed"); startExtraDownload("done"); });
  await act(async () => take("extra:failed").reject(new Error("Download failed")));
  expect(current.hasError).toBe(true);
  const error = current.msg;
  expect(current.jobs[0].error).toBe(error);
  await act(async () => startExtraDownload("active"));
  await act(async () => take("extra:done").resolve({ ok: true }));
  expect(current.hasError).toBe(true);
  expect(current.msg).toBe(error);
  await act(async () => dismissJob("extra:active"));
  expect(current.busyKeys).toEqual({ active: true });
  await act(async () => dismissJob("extra:failed"));
  expect(current.hasError).toBe(false);
  expect(current.jobs.map(job => job.id)).toEqual(["extra:done", "extra:active"]);
  await act(async () => dismissFinished());
  expect(current.jobs.map(job => job.id)).toEqual(["extra:active"]);
  expect(current.progByKey.done).toBeUndefined();
  await act(async () => extraEvent({ payload: { key: "done", phase: "error", message: "Late event" } }));
  expect(current.jobs).toHaveLength(1);
  expect(current.hasError).toBe(false);
});

it("resets a retried job without clearing another job's failure", async () => {
  await act(async () => { startExtraDownload("a"); startExtraDownload("b"); });
  await act(async () => { take("extra:a").reject(new Error("A")); take("extra:b").reject(new Error("B")); });
  const errorB = current.jobs.find(job => job.key === "b")?.error;
  await act(async () => startExtraDownload("a", "Retry A"));
  const retry = current.jobs.find(job => job.key === "a")!;
  expect(retry.phase).toBe("run");
  expect(retry.done).toBe(0);
  expect(retry.error).toBeUndefined();
  expect(current.msg).toBe(errorB);
  expect(current.hasError).toBe(true);
});

it("ignores a late cancellation failure from an earlier attempt even within the same millisecond", async () => {
  vi.spyOn(Date, "now").mockReturnValue(100);
  let rejectOldCancel!: (error: unknown) => void;
  await act(async () => startExtraDownload("same"));
  bridge.invoke.mockImplementationOnce(() => new Promise((_, reject) => { rejectOldCancel = reject; }));
  await act(async () => cancelExtraDownload("same"));
  await act(async () => take("extra:same").resolve({ cancelled: true }));
  await act(async () => { startExtraDownload("same"); cancelExtraDownload("same"); });
  await act(async () => rejectOldCancel(new Error("Old cancel failed")));
  expect(current.jobs[0].phase).toBe("cancelling");
  expect(current.hasError).toBe(false);
  await act(async () => take("extra:same").resolve({ cancelled: true }));
});

it("keeps the task running when its cancellation command fails", async () => {
  await act(async () => startVulkanDownload());
  bridge.invoke.mockRejectedValueOnce(new Error("Cancel command failed"));
  await act(async () => cancelVulkanDownload());
  expect(current.vulkanBusy).toBe(true);
  expect(current.vulkanCancelling).toBe(false);
  expect(current.jobs[0].phase).toBe("run");
  expect(current.vulkanError).toBeTruthy();
  await act(async () => take("vulkan").resolve({ ok: true }));
  expect(current.jobs[0].phase).toBe("done");
  expect(current.hasError).toBe(false);
});
