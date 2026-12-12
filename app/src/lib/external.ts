import { invoke } from "./invoke";
import { isDesktop } from "./host";

/** Open a link in the user's own browser. */
export async function openExternal(url: string): Promise<void> {
  if (!url) return;
  if (!isDesktop()) {
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  await invoke("open_external", { url });
}
