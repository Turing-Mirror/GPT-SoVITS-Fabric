/**
 * 局域网网页端的文件选择。
 *
 * 桌面版的选择命令在电脑上弹原生对话框，网页端做不到。这里改用浏览器自带的文件选择，
 * 把选中的文件上传到电脑上本设备的上传目录，再把上传后的路径交给原来的业务命令。
 * 返回值与桌面命令一致：取消时为 null。
 */
import { pickPath as nativePickPath } from "trm-ui/fabric";
import { isLan, lanInvoke, lanUpload } from "./host";

type Rpc = <T>(cmd: string, args: Record<string, unknown>) => Promise<T>;

const AUDIO = ".wav,.mp3,.flac,.m4a,.ogg,.wma,.aac";
const IMAGE = ".png,.jpg,.jpeg,.webp,.bmp";

type Choose = { accept?: string; multiple?: boolean; directory?: boolean };

/** 打开浏览器的文件选择框。取消时返回空数组。 */
export function chooseFiles({ accept, multiple, directory }: Choose): Promise<File[]> {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    if (accept) input.accept = accept;
    input.multiple = Boolean(multiple || directory);
    if (directory) input.setAttribute("webkitdirectory", "");
    input.style.display = "none";
    let settled = false;
    const done = (files: File[]) => {
      if (settled) return;
      settled = true;
      input.remove();
      resolve(files);
    };
    input.addEventListener("change", () => done(Array.from(input.files ?? [])));
    input.addEventListener("cancel", () => done([]));
    document.body.appendChild(input);
    input.click();
  });
}

const upload = (files: File[]) => Promise.all(files.map((f) => lanUpload(f, f.name)));
const isList = (f: File) => f.name.toLowerCase().endsWith(".list");
const AUDIO_EXTS = AUDIO.split(",");
const isAudio = (f: File) => AUDIO_EXTS.some((ext) => f.name.toLowerCase().endsWith(ext));

/** 一组文件（可含一个 .list）放进同一个目录，返回 .list 路径和目录。 */
async function importGroup(rpc: Rpc, files: File[]) {
  return rpc<{ path: string | null; dir: string }>("lan_dataset_import", { files: await upload(files) });
}

function readDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
}

/** 选一个文件夹里的音频并上传，返回电脑上的目录。 */
async function pickAudioFolder(rpc: Rpc): Promise<string | null> {
  const files = (await chooseFiles({ directory: true })).filter(isAudio);
  if (!files.length) return null;
  return (await importGroup(rpc, files)).dir;
}

/** 选一个 .list 及其音频（可多选），返回 .list 路径。 */
async function pickListWithAudio(rpc: Rpc): Promise<string | null> {
  const files = await chooseFiles({ accept: `.list,${AUDIO}`, multiple: true });
  if (!files.some(isList)) return null;
  return (await importGroup(rpc, files)).path;
}

async function pickOne(accept: string): Promise<string | null> {
  const [file] = await chooseFiles({ accept });
  return file ? lanUpload(file, file.name) : null;
}

/**
 * 桌面命令名到网页端处理方式。返回 undefined 表示该命令不涉及选择，照常发给后台。
 * 业务命令已带路径参数（调用方自己给了文件）时也照常发送。
 */
export async function lanPick<T>(cmd: string, a: Record<string, unknown>, rpc: Rpc): Promise<T | undefined> {
  switch (cmd) {
    case "separate_pick":
      if (a.dir) return null as T; // 输出位置由电脑决定，网页端不选。
      if (a.inputFolder) return (await pickAudioFolder(rpc)) as T;
      return (await pickOne(AUDIO)) as T;
    case "annot_pick":
      return (await pickListWithAudio(rpc)) as T;
    case "annot_pick_source":
      return (await pickAudioFolder(rpc)) as T;
    case "annot_relocate": {
      if (a.dir) return undefined;
      const dir = await pickAudioFolder(rpc);
      return dir ? rpc<T>(cmd, { ...a, dir }) : (null as T);
    }
    case "role_import_pack": {
      if (a.path) return undefined;
      const path = await pickOne(".zip");
      return path ? rpc<T>(cmd, { ...a, path }) : (null as T);
    }
    case "role_import_pick": {
      if (a.kind === "gpt") return (await pickOne(".ckpt")) as T;
      if (a.kind === "sovits") return (await pickOne(".pth")) as T;
      const files = await chooseFiles({ accept: `${AUDIO},.list`, multiple: true });
      if (!files.length) return null as T;
      if (files.some(isList)) return (await importGroup(rpc, files)).path as T;
      return (await lanUpload(files[0], files[0].name)) as T;
    }
    case "role_weight_replace": {
      if (a.src) return undefined;
      const src = await pickOne(a.kind === "gpt" ? ".ckpt" : ".pth");
      return src ? rpc<T>(cmd, { ...a, src }) : (null as T);
    }
    case "role_list_associate": {
      if (a.src) return undefined;
      const src = await pickListWithAudio(rpc);
      return src ? rpc<T>(cmd, { ...a, src }) : (null as T);
    }
    case "role_cover_pick": {
      const [file] = await chooseFiles({ accept: IMAGE });
      return (file ? await readDataUrl(file) : null) as T;
    }
    default:
      return undefined;
  }
}

/** 界面用的选择入口：桌面走 trm-ui 的原生对话框，网页端走上面的浏览器选择。 */
export function pickPath<T = string | null>(cmd: string, args: Record<string, unknown> | undefined, hint: string): Promise<T> {
  if (isLan()) return lanInvoke<T>(cmd, args);
  return nativePickPath<T>(cmd, args, hint);
}
