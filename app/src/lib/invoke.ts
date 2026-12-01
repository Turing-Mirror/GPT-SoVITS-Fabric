import { invoke as tauriInvoke, type InvokeArgs, type InvokeOptions } from "@tauri-apps/api/core";
import { commandFeature, DiagnosticFailure, unknownDiagnostic, withFeature, type Feature } from "./diagnostics";
import { isLan, lanInvoke, LanError } from "./host";

/** 桌面软件走 Tauri；局域网浏览器走 /lan/rpc，失败时带回与桌面相同的诊断结构。 */
function call<T>(command: string, ...args: [args?: InvokeArgs, options?: InvokeOptions]): Promise<T> {
  if (!isLan()) return tauriInvoke<T>(command, ...args);
  return lanInvoke<T>(command, args[0]).catch((error: unknown) => {
    throw error instanceof LanError && error.diagnostic ? error.diagnostic : error;
  });
}

/** Bridge failures have no trustworthy diagnostic evidence in the UI. Only the host classifies. */
export async function invoke<T>(command: string, ...args: [args?: InvokeArgs, options?: InvokeOptions]): Promise<T> {
  try { return await call<T>(command, ...args); }
  catch (error) { throw new DiagnosticFailure(unknownDiagnostic(error, commandFeature(command)), error); }
}

/** Explicit feature for commands whose name prefix does not match what the user is doing. */
export async function invokeFor<T>(feature: Feature, command: string, ...args: [args?: InvokeArgs, options?: InvokeOptions]): Promise<T> {
  try { return await call<T>(command, ...args); }
  catch (error) { throw new DiagnosticFailure(withFeature(error, feature), error); }
}
