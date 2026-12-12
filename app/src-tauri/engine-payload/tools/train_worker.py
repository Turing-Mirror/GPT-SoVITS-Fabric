# -*- coding: utf-8 -*-
"""GPT-SoVITS Fabric 训练 worker。

由 Rust 端（`src/train.rs`）一次性 spawn，参数走一个 JSON 文件而不是命令行 ——
数据集路径里有中文和空格是常态。stdout 一行一条 JSON，格式与 `train.rs` 的
`note_progress` 一一对应::

    {"phase":"start"}
    {"phase":"env", "device":"cuda", "version":"v2ProPlus", ...}
    {"phase":"stage",      "stage":"prepare|format|sovits|gpt",
                           "done":n, "total":n,
                           "message_code":"train.xxx", "message_params":{...},
                           "message":"（兜底原文，语言包里没登记时才显示）"}
    {"phase":"checkpoint", "stage":"sovits|gpt", "epoch":n, "path":"..."}
    {"phase":"done",  "weights":{...}}
    {"phase":"error", "message_code":"train.xxx", "message_params":{...}}

文案一律走 ``message_code``（对应语言包 ``msg.train.*``），壳侧按用户当前语言取
词。``message`` 只是兜底：新加的 code 还没进语言包时，界面至少有句英文可看，
而不是一片空白。

用法::

    Runtime\\python.exe tools/train_worker.py <request.json>

# 四个阶段

1. ``prepare`` 数据集工具链。**只在数据集里没有 ``.list`` 时才做事**：
   角色包的约定格式（``docs/DECISIONS.md`` D4）本来就带 ``<id>.list``，
   那种情况直接用。没有的话切片，然后转写；转写模型（faster-whisper /
   funasr）不随引擎发，缺了就明确报「去标注窗口自己打标」，不是静默跳过。
2. ``format`` 训练集格式化。上游 ``GPT_SoVITS/prepare_datasets`` 的三步，
   env 驱动、逐个子进程跑。产物落 ``logs/<exp>/``。
3. ``sovits`` s2 微调。全参版本走 ``GPT_SoVITS/s2_train.py``，LoRA 版本
   （v3/v4/V5，上游 ``v3v4set``）走 ``GPT_SoVITS/s2_train_v3_lora.py``。
4. ``gpt`` s1 微调（``GPT_SoVITS/s1_train.py``）。

版本清单、底模路径、配置模板来自 ``configs/upstream_versions.json``（由
``scripts/prepare_engine_payload.py`` 从随包上游源码生成），这里不写死版本。

# 为什么是子进程而不是 import

上游那几个脚本是 env 驱动的顶层脚本，不是可复用的函数；而且训练本身随时可能
OOM 或者被上游的 C 扩展直接拖死整个解释器。开子进程一是照着上游 webui 的用法
走（少踩一层坑），二是崩了只崩那一步，worker 还能把 ``error`` 发出去 ——
不然壳那边只看到管道断了，报「退出码 -1」，用户什么都不知道。

# 配置模板从引擎树里读，不写死

s2 的 json 和 s1 的 yaml 从 ``GPT_SoVITS/configs/`` 读出来再改几个键。上游换过
几次字段名，写死一份迟早对不上；读模板的话，我们只负责改自己关心的那几个，
其余原样。模板不在就明确报缺文件，不猜。
"""

from __future__ import annotations

import collections
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

# 安装根：payload/GPT_SoVITS/… 与 payload/tools/… 是兄弟。
ROOT = Path(__file__).resolve().parent.parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

#: 底模落点 = 上游布局 `GPT_SoVITS/pretrained_models/`。上游源码里写死的路径
#: （sv.py 的 sv_path、vocoder、v3-LoRA 底模、g2pw 的 model_source 缺省值、
#: fast_langdetect 的 cache_dir）全都按 `<cwd>/GPT_SoVITS/...` 解析，底模放
#: 在顶层 `pretrained_models/` 的话上游一个都找不到。与 `engine_assets.rs`
#: 的 `engine_core_files` 是同一套约定 —— 不然「预检说齐了、训练说缺」。
PRETRAINED = "GPT_SoVITS/pretrained_models"

def _load_versions() -> dict:
    """上游版本表。缺了就是负载不完整，训练无从谈起。"""
    try:
        doc = json.loads((ROOT / "configs" / "upstream_versions.json").read_text(encoding="utf-8"))
        return doc.get("versions") or {}
    except (OSError, ValueError):
        return {}


VERSIONS = _load_versions()

CNHUBERT_DIR = f"{PRETRAINED}/chinese-hubert-base"
BERT_DIR = f"{PRETRAINED}/chinese-roberta-wwm-ext-large"
#: v2Pro 系列的说话人验证模型。路径与上游 `sv.py` 写死的相对路径一致 ——
#: Pro 模型的**推理**也加载它（`init_vits_weights` → `init_sv_model`），
#: 所以它归 engine-core 必装，不是训练专属。训练侧见 `format_steps` 的注释，
#: 缺了不会报错只会出废模型。
SV_PATH = f"{PRETRAINED}/sv/pretrained_eres2netv2w24s4ep4.ckpt"

STAGES = ("prepare", "format", "sovits", "gpt")

AUDIO_EXT = (".wav", ".flac", ".mp3", ".m4a", ".ogg", ".opus", ".aac", ".wma")


# ---------------------------------------------------------------------------
# 协议
# ---------------------------------------------------------------------------

def emit(**kw) -> None:
    if kw.get("phase") == "error" and "checkpoint_unsafe" in str(kw):
        kw["message_code"] = "s.checkpointUnsafe"
    if kw.get("phase") == "error":
        import traceback
        kw.setdefault("stage", _CURRENT.get("stage", "prepare"))
        kw.setdefault("backend", _CURRENT.get("device"))
        kw.setdefault("batch", _CURRENT.get(f'{kw["stage"]}_batch'))
        chain = traceback.format_exc()
        if chain != "NoneType: None\n":
            kw.setdefault("traceback", chain)
    line = json.dumps(kw, ensure_ascii=False) + "\n"
    try:
        sys.stdout.write(line)
        sys.stdout.flush()
    except (OSError, UnicodeEncodeError):
        try:
            sys.stdout.buffer.write(line.encode("utf-8", errors="replace"))
            sys.stdout.buffer.flush()
        except Exception:
            pass


def say(stage: str, code: str, fallback: str, *, done=None, total=None, **params) -> None:
    """一条进度。`code` 对应语言包 msg.train.<code>，`fallback` 是兜底原文。

    `done` / `total` 既是进度条的分子分母，也自动进 `message_params` —— 「第 3 /
    20 轮」这类文案要用到它们，而在调用处再写一遍 `total=…` 会和这里的具名参数
    撞名。
    """
    _CURRENT["stage"] = stage
    msg = {"phase": "stage", "stage": stage,
           "message_code": f"train.{code}", "message": fallback}
    if done is not None:
        msg["done"] = done
        params.setdefault("done", str(done))
    if total is not None:
        msg["total"] = total
        params.setdefault("total", str(total))
    if params:
        msg["message_params"] = params
    emit(**msg)


class Fail(Exception):
    """能翻译的失败。壳侧按 code 取词，params 填空。"""

    # 第一个参数不叫 code：语言包里的占位符就有 {code}（退出码），
    # 作为关键字参数传进 params 时会和它撞名。
    def __init__(self, msg_code: str, fallback: str, **params) -> None:
        super().__init__(fallback)
        self.code = f"train.{msg_code}"
        self.fallback = fallback
        self.params = params


def _ensure_stdio_utf8() -> None:
    for stream in (sys.stdout, sys.stderr):
        try:
            if hasattr(stream, "reconfigure"):
                stream.reconfigure(encoding="utf-8", errors="replace")
        except Exception:
            pass


# ---------------------------------------------------------------------------
# 请求
# ---------------------------------------------------------------------------

def normalize(raw: dict) -> dict:
    """请求字段与 `train.rs` 的 `TrainReq` 一一对应。

    这里再钳一次范围不是多余：壳那边已经在 `preflight` 里判过，但 worker 也可能
    被人手工调起来（排障时就是这么用的），钳一下比训到一半才发现参数离谱好。
    """
    exp = str(raw.get("exp") or "").strip()
    if not exp:
        raise Fail("name_invalid", "experiment name is empty")
    version = str(raw.get("version") or "")
    info = VERSIONS.get(version)
    if not info or not info.get("trainable"):
        raise Fail("bad_version", f"unsupported version: {version}", version=version)

    def num(key: str, default: int, hi: int) -> int:
        return max(1, min(hi, int(raw.get(key) or default)))

    return {
        "exp": exp,
        "dataset": str(raw.get("dataset") or ""),
        "version": version,
        "info": info,
        "sovits_epoch": num("sovits_epoch", 8, 200),
        "sovits_batch": num("sovits_batch", 4, 64),
        "sovits_save_every": num("sovits_save_every", 4, 200),
        "gpt_epoch": num("gpt_epoch", 15, 200),
        "gpt_batch": num("gpt_batch", 4, 64),
        "gpt_save_every": num("gpt_save_every", 5, 200),
        "save_every_weights": bool(raw.get("save_every_weights", True)),
        "lora_rank": num("lora_rank", 32, 256),
        "learning_rate": float(raw.get("learning_rate") or 1e-4),
        "device": str(raw.get("device") or "cpu"),
        "is_half": bool(raw.get("is_half")),
        "resume": bool(raw.get("resume")),
        "output_dir": str(raw.get("output_dir") or ""),
        # 两个落点由壳算好传过来；手工调起来排障时用这两个兜底，
        # 兜底值要和 `train.rs::exp_root` / `synth::characters_dir` 对上。
        "exp_dir": str(raw.get("exp_dir") or (ROOT / "User_Data" / "train" / exp)),
        "role_dir": str(
            raw.get("role_dir") or (ROOT / "User_Data" / "characters" / safe_id(exp))
        ),
    }


def safe_id(name: str) -> str:
    """和 Rust 侧 `characters::safe_id` 同一套清洗：只留字母数字和 `-_`，
    其余折成 `-`，全小写。两边算不出同一个目录名，训完的角色就会落在
    合成台扫不到的地方。"""
    out = []
    for ch in name.strip().lower():
        out.append(ch if (ch.isascii() and (ch.isalnum() or ch in "-_")) else "-")
    cleaned = "".join(out).strip("-")
    return cleaned or "role"


def need(rel: str, code: str, fallback: str, **params) -> Path:
    p = ROOT / rel
    if not p.exists():
        raise Fail(code, fallback, **params)
    return p


# ---------------------------------------------------------------------------
# 跑子进程
# ---------------------------------------------------------------------------

def _no_window() -> dict:
    """Windows 上别弹黑框。训练要开十来个子进程，弹十来次没法看。"""
    if os.name != "nt":
        return {}
    return {"creationflags": 0x08000000}  # CREATE_NO_WINDOW


import re

#: 上游两个训练脚本报轮数的写法。s2 是自己 print 的 `====> Epoch: 12`；
#: s1 走 lightning，进度条上是 `Epoch 11:`（0 基，所以要加一）。
EPOCH_PATTERNS = (
    (re.compile(r"====>\s*Epoch:\s*(\d+)"), 0),
    (re.compile(r"\bEpoch\s+(\d+)\s*[:/]"), 1),
)


def _epoch_of(line: str) -> int | None:
    for pat, offset in EPOCH_PATTERNS:
        m = pat.search(line)
        if m:
            try:
                return int(m.group(1)) + offset
            except ValueError:
                return None
    return None


def run_step(argv: list[str], env: dict, *, stage: str, label: str,
             total_epoch: int = 0) -> None:
    """跑一个上游脚本。失败时把最后几行 stderr 带上来。

    不带 stderr 的话，用户看到的是「该步骤失败（退出码 1）」—— 一句等于没说的
    话。上游的报错本身通常是有用的（缺文件、显存不够、标注格式不对）。

    `total_epoch` 给了的话，顺带从上游的输出里抠轮数往上报。**这一条不是锦上
    添花**：两段微调各要跑几个小时，不报轮数的话进度条从头到尾停在 0，用户
    分不出「在训」和「卡死了」，也没法判断关掉软件明天还能不能接着跑。
    """
    _CURRENT["stage"] = stage
    print(f"[stage={stage}]", file=sys.stderr, flush=True)
    proc = subprocess.Popen(
        argv,
        cwd=str(ROOT),
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
        bufsize=1,
        **_no_window(),
    )
    # 留够一整段 traceback 给诊断，但有上限：训练要跑几个小时，进度条每秒几十行，
    # 全留着会一直吃内存。
    tail: collections.deque[str] = collections.deque(maxlen=400)
    last_epoch = -1
    assert proc.stdout is not None
    for line in proc.stdout:
        line = line.rstrip()
        if not line:
            continue
        # 上游自己的输出原样转到 stderr，壳把 stderr 直接落进日志文件 ——
        # 排障时那份日志就是全部现场。stdout 是协议，不能混。
        print(line, file=sys.stderr)
        if _TRAIN_LOG is not None:
            try:
                _TRAIN_LOG.write(line + "\n")
                _TRAIN_LOG.flush()
            except OSError:
                pass
        tail.append(line)
        if total_epoch:
            n = _epoch_of(line)
            # 只在轮数真的往前走时报一次。lightning 的进度条一秒刷几十行，
            # 逐行报等于把管道刷爆，壳那边光解析 JSON 就吃掉一个核。
            if n is not None and n > last_epoch:
                last_epoch = n
                say(stage, "epoch", f"epoch {n} / {total_epoch}",
                    done=min(n, total_epoch), total=total_epoch, epoch=str(n))
    code = proc.wait()
    proc.stdout.close()
    if code != 0:
        joined = "\n".join(tail)
        if _looks_like_oom(joined):
            raise Fail("oom", joined, batch=str(_CURRENT.get(f"{stage}_batch", "")), stage=stage)
        raise Fail("step_failed", f"{label} failed (exit {code})\n{joined}",
                   step=label, code=str(code))


def _looks_like_oom(text: str) -> bool:
    low = text.lower()
    return "out of memory" in low or "cuda oom" in low or "outofmemoryerror" in low


#: 当前请求。只给报错时填参数用（比如 OOM 要报当前批大小）。
_CURRENT: dict = {}

#: 落进 exp_dir/train.log 的句柄。上游子进程的输出除了转 stderr（进壳的
#: 运行日志）还要在这留一份 —— 壳的自检（OOM、训到第几轮、阶段产物对不对）
#: 读的都是这份按实验分开的日志。
_TRAIN_LOG = None


def base_env(req: dict) -> dict:
    env = dict(os.environ)
    env["TORCH_FORCE_WEIGHTS_ONLY_LOAD"] = "1"
    # 上游脚本用 `from text.cleaner import ...`、`import utils` 这种裸导入，
    # 整合包靠 site-packages 里一个 .pth 把 `GPT_SoVITS/` 加进路径；我们的
    # Runtime 没有那个 .pth，所以两层都显式给。
    env["PYTHONPATH"] = os.pathsep.join(
        [str(ROOT), str(ROOT / "GPT_SoVITS"), env.get("PYTHONPATH", "")]
    ).rstrip(os.pathsep)
    env["PYTHONIOENCODING"] = "utf-8"
    env["is_half"] = "True" if req["is_half"] else "False"
    # 上游一律读这个变量决定用哪张卡；CPU 上传空串（它据此走 cpu 分支）。
    env["_CUDA_VISIBLE_DEVICES"] = "0" if req["device"] == "cuda" else ""
    env["i_part"] = "0"
    env["all_parts"] = "1"
    return env


# ---------------------------------------------------------------------------
# 阶段 1：数据集工具链
# ---------------------------------------------------------------------------

def find_list(dataset: Path) -> Path | None:
    """数据集里现成的标注文件。角色包按 D4 的约定本来就带一份。"""
    if dataset.is_file() and dataset.suffix.lower() == ".list":
        return dataset
    if not dataset.is_dir():
        return None
    lists = sorted(dataset.rglob("*.list"))
    return lists[0] if lists else None


def audio_files(dataset: Path) -> list[Path]:
    if not dataset.is_dir():
        return []
    return sorted(
        p for p in dataset.rglob("*")
        if p.is_file() and p.suffix.lower() in AUDIO_EXT
    )


def stage_prepare(req: dict, opt_dir: Path) -> Path:
    """产出（或直接沿用）标注文件 `.list`。

    **这一阶段大多数时候什么都不做。** 从社区页装来的角色包、以及在标注窗口里
    校对过的数据集，都已经带着 `.list` 了 —— 那才是正常路径。切片和转写是给
    「用户扔进来一堆原始音频」准备的兜底。
    """
    dataset = Path(req["dataset"])
    existing = find_list(dataset)
    if existing is not None:
        rows = parse_list(existing)
        if not rows:
            raise Fail("list_empty", f"{existing.name} has no usable lines",
                       name=existing.name)
        say("prepare", "skip_prepare", "using the existing annotation file",
            done=1, total=1, name=existing.name, count=str(len(rows)))
        return existing
    return transcribe_audio(dataset, opt_dir, req["exp"], req)


def transcribe_audio(dataset: Path, opt_dir: Path, name: str, req: dict) -> Path:
    files = audio_files(dataset)
    if not files:
        raise Fail("dataset_missing", f"no audio under {dataset}", path=str(dataset))

    slicer = ROOT / "tools" / "slice_audio.py"
    if not slicer.is_file():
        raise Fail("no_slicer", "tools/slice_audio.py is missing")

    sliced = opt_dir / "sliced"
    sliced.mkdir(parents=True, exist_ok=True)
    say("prepare", "slicing", "slicing the source audio", done=0, total=len(files))
    env = base_env(req)
    if req["device"] == "cpu":
        env["CUDA_VISIBLE_DEVICES"] = ""
    used_names = set()
    with tempfile.TemporaryDirectory(dir=opt_dir) as work:
        work_dir = Path(work)
        for index, source in enumerate(files, start=1):
            run_step(
                [sys.executable, str(slicer), str(source), work,
                 "-34", "4000", "300", "10", "500", "0.9", "0.25", "0", "1"],
                env, stage="prepare", label="slice_audio",
            )
            # Recordings in different subfolders can share the same file name.
            for clip in work_dir.glob("*.wav"):
                filename = clip.name
                while filename.casefold() in used_names:
                    filename = f"{index}_{filename}"
                used_names.add(filename.casefold())
                clip.replace(sliced / filename)
            say("prepare", "slicing", "slicing the source audio",
                done=index, total=len(files))
    if not any(sliced.glob("*.wav")):
        raise Fail("no_transcript", "no audio slices were produced")

    asr = _pick_asr()
    if asr is None:
        # 转写模型不随引擎发。与其静默产出一个空标注、让后面三个阶段跑出一个
        # 废模型，不如在这里停住并告诉用户下一步该点哪儿。
        raise Fail(
            "no_asr",
            "no ASR model is installed; label the slices in the annotation window",
            path=str(sliced),
        )
    say("prepare", "transcribing", "transcribing the slices")
    out_list = opt_dir / f"{name}.list"
    produced = opt_dir / f"{sliced.name}.list"
    produced.unlink(missing_ok=True)
    lang = req.get("lang") or "auto"
    run_step(
        [sys.executable, str(asr), "-i", str(sliced), "-o", str(opt_dir),
         "-s", "large-v3", "-l", lang, "-p", "float16" if req["is_half"] else "float32"],
        env, stage="prepare", label="asr",
    )
    if not produced.is_file() or not parse_list(produced):
        raise Fail("no_transcript", "the ASR step produced no .list file")
    if produced != out_list:
        shutil.move(str(produced), str(out_list))
    return out_list


def create_annotation(
    dataset: Path,
    datasets_dir: Path,
    device: str,
    speaker: str | None = None,
    lang: str = "auto",
) -> Path:
    """Create an editable dataset without starting a training job."""
    clean_speaker = (speaker or "").strip().replace("|", "｜").replace("\r", " ").replace("\n", " ")[:64]
    name = clean_speaker or dataset.name[:64] or "dataset"
    clean_lang = (lang or "auto").strip() or "auto"
    datasets_dir.mkdir(parents=True, exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix="dataset-", dir=datasets_dir))
    try:
        annotation = transcribe_audio(dataset, output, name, {
            "device": device, "is_half": device == "cuda", "lang": clean_lang,
        })
        transcripts = {row["abs"]: row for row in parse_list(annotation)}
        rows = []
        default_lang = "auto" if clean_lang == "auto" else clean_lang.upper()
        for clip in sorted((output / "sliced").glob("*.wav")):
            row = transcripts.get(str(clip.resolve()), {})
            relative = clip.relative_to(output).as_posix()
            row_lang = default_lang if clean_lang != "auto" else (row.get("lang") or "auto")
            rows.append(f"{relative}|{name}|{row_lang}|{row.get('text', '')}")
        if not any(row["text"] for row in transcripts.values()):
            raise Fail("no_transcript", "no speech was transcribed")
        annotation.write_text("\n".join(rows) + "\n", encoding="utf-8")
        return annotation
    except Exception:
        shutil.rmtree(output, ignore_errors=True)
        raise


def _pick_asr() -> Path | None:
    for rel in ("tools/asr/fasterwhisper_asr.py", "tools/asr/funasr_asr.py"):
        p = ROOT / rel
        if p.is_file():
            return p
    return None


def parse_list(path: Path) -> list[dict]:
    """`音频路径|说话人|语种|文本`。与 synth_worker.parse_list 同一套解析。"""
    rows: list[dict] = []
    base = path.parent
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split("|", 3)
        if len(parts) != 4:
            continue
        rows.append({"wav": parts[0], "speaker": parts[1],
                     "lang": parts[2], "text": parts[3],
                     "abs": str((base / parts[0]).resolve())})
    return rows


# ---------------------------------------------------------------------------
# 阶段 2：训练集格式化
# ---------------------------------------------------------------------------

#: 上游 prepare_datasets 的各步与产物。产物名与 `train.rs` 的
#: `STAGE_ARTIFACTS` 必须对齐 —— 那张表是清理判据，对不上就是删错东西。
#:
#: **`2-get-sv.py` 只在 Pro 版本上跑，但在那些版本上它不是可选项。**
#: 上游 `webui.py:911` 的判据就是 `if "Pro" in version:`；它读 `5-wav32k`、
#: 写 `7-sv_cn`，所以位置必须夹在 hubert 和 semantic 中间。
#:
#: 漏掉它的后果不是报错，是**静默出废模型**：`module/data_utils.py:113-131`
#: 把读 `7-sv_cn/<name>.pt` 那一段整个包在裸 except 里，文件缺了就打一行
#: `load audio or ssl error!!!!!!` 然后拿 `torch.zeros(1, 20480)` 顶上继续训。
#: 训得完、loss 也在动，交出来的是说话人嵌入全为零的模型 —— 几小时显卡时间
#: 换一个听不出是谁的音色，而且没有任何一处告诉用户出事了。
_STEP_TEXT = ("1-get-text.py", "2-name2text.txt")
_STEP_HUBERT = ("2-get-hubert-wav32k.py", "5-wav32k")
_STEP_SV = ("2-get-sv.py", "7-sv_cn")
_STEP_SEMANTIC = ("3-get-semantic.py", "6-name2semantic.tsv")

#: 上游脚本按 i_part 分片落盘：`1-get-text.py` 写 `2-name2text-0.txt`，
#: `3-get-semantic.py` 写 `6-name2semantic-0.tsv` —— 正式名是 webui.py 在
#: 全部跑完后拼出来的（webui.py:820-827 拼接、1004-1011 补 tsv 表头）。
#: 不做这一步的话产物检查永远失败，s1_train 也读不到训练集文件。
#: 值是 (分片前缀, 合并时要补的表头)。
_MERGED_ARTIFACTS = {
    "2-name2text.txt": ("2-name2text", None),
    "6-name2semantic.tsv": ("6-name2semantic", "item_name\tsemantic_audio"),
}


def _merge_parts(opt_dir: Path, artifact: str) -> None:
    """把 `<前缀>-<i>.<后缀>` 分片拼成正式产物，与上游 webui.py 的收尾一致。

    all_parts 恒为 1，但按通配合并对续跑和手工分片都成立。分片文件合并后删除，
    与上游相同。
    """
    prefix, header = _MERGED_ARTIFACTS[artifact]
    ext = artifact.rsplit(".", 1)[1]
    parts = sorted(
        opt_dir.glob(f"{prefix}-*.{ext}"),
        key=lambda p: p.stem.rsplit("-", 1)[-1].zfill(8),
    )
    if not parts:
        return
    lines: list[str] = []
    for p in parts:
        lines += p.read_text(encoding="utf-8").strip("\n").split("\n")
        p.unlink()
    if header is not None:
        lines.insert(0, header)
    (opt_dir / artifact).write_text("\n".join(lines) + "\n", encoding="utf-8")


def format_steps(info: dict) -> tuple[tuple[str, str], ...]:
    """这个版本要跑哪几步格式化。判据见版本表的 needs_sv（上游：版本名带 Pro）。"""
    if info.get("needs_sv"):
        return (_STEP_TEXT, _STEP_HUBERT, _STEP_SV, _STEP_SEMANTIC)
    return (_STEP_TEXT, _STEP_HUBERT, _STEP_SEMANTIC)


def stage_format(req: dict, list_path: Path, opt_dir: Path) -> None:
    rows = parse_list(list_path)
    if not rows:
        raise Fail("list_empty", f"{list_path.name} has no usable lines",
                   name=list_path.name)
    missing = [r for r in rows if not Path(r["abs"]).is_file()][:5]
    if missing:
        raise Fail("wav_missing", f"annotation points at a missing file: {missing[0]['wav']}",
                   name=missing[0]["wav"])

    # 上游按「文件名」找音频：取路径的 basename 拼到 inp_wav_dir 上
    # （2-get-hubert-wav32k.py），子目录里的音频（角色包的 audios/ 布局）因此
    # 一条都找不到；它又把每条失败吞掉，这一步照样「成功」，直到 s2 训练拿到
    # 空数据集除零。所以交给上游的是一份绝对路径的副本，inp_wav_dir 留空。
    # 产物也按文件名存，不同目录下的同名文件会互相覆盖，先拦住。
    seen: dict[str, str] = {}
    for r in rows:
        key = Path(r["abs"]).name.lower()
        if seen.setdefault(key, r["abs"]) != r["abs"]:
            raise Fail("dup_name", f"two audio files share the name {Path(r['abs']).name}",
                       name=Path(r["abs"]).name)
    opt_dir.mkdir(parents=True, exist_ok=True)
    feed = opt_dir / "input.list"
    feed.write_text(
        "".join(f"{r['abs']}|{r['speaker']}|{r['lang']}|{r['text']}\n" for r in rows),
        encoding="utf-8",
    )

    env = base_env(req)
    env["inp_text"] = str(feed)
    env["inp_wav_dir"] = ""
    env["exp_name"] = req["exp"]
    env["opt_dir"] = str(opt_dir)
    env["bert_pretrained_dir"] = str(need(
        BERT_DIR, "bert_missing", "the BERT base model is missing"))
    env["cnhubert_base_dir"] = str(need(
        CNHUBERT_DIR, "hubert_missing", "the cnhubert base model is missing"))
    info = req["info"]
    env["pretrained_s2G"] = str(need(
        info["s2G"], "pretrained_missing",
        f"the {req['version']} base model is missing", version=req["version"]))
    s2cfg = info["s2_config"]
    env["s2config_path"] = str(need(
        s2cfg, "config_missing", f"{s2cfg} is missing", name=Path(s2cfg).name))
    env["version"] = req["version"]

    steps = format_steps(info)
    if _STEP_SV in steps:
        # Pro 版本上这是硬依赖，不是「有就用」。缺了要当场停，
        # 否则就滑进上面注释里那个全零嵌入的坑。
        env["sv_path"] = str(need(
            SV_PATH, "sv_missing",
            "the speaker-verification model for v2Pro is missing",
            version=req["version"]))

    total = len(steps)
    for i, (script, artifact) in enumerate(steps):
        # 续跑：产物在就跳过。格式化一步动辄十几分钟，重跑一遍纯属白等。
        if req["resume"] and (opt_dir / artifact).exists():
            say("format", "skip_step", "reusing the existing artifact",
                done=i + 1, total=total, name=artifact)
            continue
        say("format", "formatting", "building the training set",
            done=i, total=total, name=script)
        path = need(f"GPT_SoVITS/prepare_datasets/{script}",
                    "script_missing", f"{script} is missing", name=script)
        run_step([sys.executable, str(path)], env, stage="format", label=script)
        if artifact in _MERGED_ARTIFACTS:
            _merge_parts(opt_dir, artifact)
        if not (opt_dir / artifact).exists():
            raise Fail("no_artifact", f"{script} produced no {artifact}",
                       name=artifact, step=script)
        # 上游逐条吞掉解码失败，目录在、里面空也算「成功」。
        if artifact == _STEP_HUBERT[1] and not any((opt_dir / artifact).iterdir()):
            raise Fail("no_audio", "none of the audio files could be read")
    say("format", "formatted", "the training set is ready", done=total, total=total)


# ---------------------------------------------------------------------------
# 阶段 3 / 4：两段微调
# ---------------------------------------------------------------------------

def stage_sovits(req: dict, opt_dir: Path, weights_dir: Path) -> None:
    info = req["info"]
    version = req["version"]
    lora = bool(info.get("lora"))
    s2cfg = info["s2_config"]
    tmpl = need(s2cfg, "config_missing", f"{s2cfg} is missing", name=Path(s2cfg).name)
    cfg = json.loads(tmpl.read_text(encoding="utf-8"))

    def base(rel: str) -> str:
        return str(need(rel, "pretrained_missing",
                        f"the {version} base model is missing", version=version))

    # 只改我们关心的那几个键，其余原样从模板带过来 —— 上游换过几次字段名，
    # 写死一整份 config 迟早对不上。键名与上游 webui 的 open1Ba 一致。
    epochs = req["sovits_epoch"]
    cfg.setdefault("train", {})
    cfg["train"].update({
        "batch_size": req["sovits_batch"],
        "epochs": epochs,
        "learning_rate": req["learning_rate"],
        "save_every_epoch": req["sovits_save_every"],
        "if_save_latest": True,
        "if_save_every_weights": req.get("save_every_weights", True),
        "pretrained_s2G": base(info["s2G"]),
        # LoRA 版本没有判别器底模，上游 webui 传空串。
        "pretrained_s2D": "" if lora else base(info["s2D"]),
        "gpu_numbers": "0" if req["device"] == "cuda" else "",
        "fp16_run": req["is_half"],
        "grad_ckpt": False,
        "lora_rank": str(req["lora_rank"]),
    })
    cfg.setdefault("data", {})["exp_dir"] = str(opt_dir)
    cfg["s2_ckpt_dir"] = str(opt_dir)
    cfg["save_weight_dir"] = str(weights_dir)
    cfg["name"] = req["exp"]
    cfg["version"] = version
    cfg.setdefault("model", {})["version"] = version

    tmp = opt_dir / "s2_config.json"
    tmp.write_text(json.dumps(cfg, ensure_ascii=False, indent=2), encoding="utf-8")
    # 检查点目录：全参是 `logs_s2_<版本>`（s2_train 不自己建，上游 webui 起训
    # 前替它建好），LoRA 是 `logs_s2_<版本>_lora_<秩>`（脚本自己建）。
    ckpt_dir = opt_dir / (f"logs_s2_{version}_lora_{req['lora_rank']}" if lora
                          else f"logs_s2_{version}")
    ckpt_dir.mkdir(parents=True, exist_ok=True)

    name = "s2_train_v3_lora.py" if lora else "s2_train.py"
    script = need(f"GPT_SoVITS/{name}", "script_missing",
                  f"GPT_SoVITS/{name} is missing", name=name)
    say("sovits", "sovits_started", "fine-tuning SoVITS", done=0, total=epochs)
    run_step([sys.executable, str(script), "--config", str(tmp)],
             base_env(req), stage="sovits", label=name.removesuffix(".py"),
             total_epoch=epochs)
    _report_ckpts("sovits", ckpt_dir)
    say("sovits", "sovits_done", "SoVITS fine-tuning finished", done=epochs, total=epochs)


def stage_gpt(req: dict, opt_dir: Path, weights_dir: Path) -> None:
    import yaml  # 上游自己就依赖 pyyaml；缺了说明 Runtime 不完整

    info = req["info"]
    s1cfg = info["s1_config"]
    tmpl = need(s1cfg, "config_missing", f"{s1cfg} is missing", name=Path(s1cfg).name)
    cfg = yaml.safe_load(tmpl.read_text(encoding="utf-8")) or {}

    cfg.setdefault("train", {})
    cfg["train"].update({
        "batch_size": req["gpt_batch"],
        "epochs": req["gpt_epoch"],
        "save_every_n_epoch": req["gpt_save_every"],
        "if_save_latest": True,
        "if_save_every_weights": req.get("save_every_weights", True),
        "exp_name": req["exp"],
        "precision": "16-mixed" if req["is_half"] else "32",
        # `s1_train.py:99` 直接 `config["train"]["half_weights_save_dir"]`，
        # 而 s1longer-v2.yaml 模板里没有这个键 —— 不写进去就是 KeyError，
        # GPT 微调开跑即崩。它读的是配置，不是环境变量。
        "half_weights_save_dir": str(weights_dir),
    })
    cfg["train_semantic_path"] = str(opt_dir / "6-name2semantic.tsv")
    cfg["train_phoneme_path"] = str(opt_dir / "2-name2text.txt")
    # 跟上游同名（webui.py 的 open1Bb 用 `logs_s1_<version>`），免得同一个
    # 实验换版本重训时两次的 TensorBoard 日志和 ckpt 混在一个目录里。
    cfg["output_dir"] = str(opt_dir / f"logs_s1_{req['version']}")
    cfg["pretrained_s1"] = str(need(info["s1"], "pretrained_missing",
                                    f"the GPT base model {Path(info['s1']).name} is missing",
                                    version=req["version"]))
    cfg.setdefault("data", {})["max_eval_sample"] = cfg.get("data", {}).get(
        "max_eval_sample", 8)

    tmp = opt_dir / "s1_config.yaml"
    tmp.write_text(yaml.safe_dump(cfg, allow_unicode=True, sort_keys=False),
                   encoding="utf-8")

    env = base_env(req)
    # `hz` 是上游 s1 侧唯一真读的环境变量（webui.py 在起 s1_train 前设的）。
    # 权重落点走的是配置里的 half_weights_save_dir，不是 *_weight_root ——
    # 那两个环境变量 s1_train.py 一处都没读，设了等于没设。
    env["hz"] = "25hz"

    script = need("GPT_SoVITS/s1_train.py", "script_missing",
                  "GPT_SoVITS/s1_train.py is missing", name="s1_train.py")
    say("gpt", "gpt_started", "fine-tuning GPT", done=0, total=req["gpt_epoch"])
    run_step([sys.executable, str(script), "--config_file", str(tmp)],
             env, stage="gpt", label="s1_train",
             total_epoch=req["gpt_epoch"])
    # s1_train 把 ckpt 落在 `<output_dir>/ckpt/`，半精度权重另落
    # half_weights_save_dir；_report_ckpts 是递归扫的，前者能覆盖到。
    _report_ckpts("gpt", opt_dir / f"logs_s1_{req['version']}")
    say("gpt", "gpt_done", "GPT fine-tuning finished",
        done=req["gpt_epoch"], total=req["gpt_epoch"])


def _report_ckpts(stage: str, d: Path) -> None:
    """把这一段落下的检查点报给壳。断点续跑要靠它判断走到哪了。"""
    if not d.is_dir():
        return
    for p in sorted(d.rglob("*")):
        if p.is_file() and p.suffix in (".pth", ".ckpt"):
            emit(phase="checkpoint", stage=stage, path=str(p),
                 bytes=p.stat().st_size)


# ---------------------------------------------------------------------------
# 收尾：把两个权重拼成一个角色
# ---------------------------------------------------------------------------

def weight_epoch(exp: str, kind: str, file: str) -> dict | None:
    pattern = (rf"{re.escape(exp)}_e([0-9]+)_s([0-9]+)(?:_l[0-9]+)?\.pth"
               if kind == "sovits" else rf"{re.escape(exp)}-e([0-9]+)\.ckpt")
    match = re.fullmatch(pattern, file)
    if match is None:
        return None
    return {"file": file, "epoch": int(match[1]),
            "step": int(match[2]) if kind == "sovits" else None}


def collect(req: dict, weights_dir: Path, list_path: Path | None, *, started_ns: int) -> dict:
    """把这次训练的两份权重拼成一个**能直接用的角色**。

    以前这里只是返回两个文件路径，权重就那么散落在 `User_Data/models/` 下 ——
    而合成台扫的是 `User_Data/characters/<id>/`，包格式还要求
    `config.json` + `models/{sovits.pth,gpt.ckpt}`。也就是说：训了几个小时，
    产出确实在盘上，合成台的角色下拉里一个都没有。用户唯一的出路是自己去
    翻目录、手动照着包格式拼一个文件夹出来。

    这和「社区页装下来的角色装进了引擎不看的目录」是同一个毛病，只是这次
    产出方是训练台。现在训完直接落成角色，回到合成台就能选。

    权重从 `weights_dir` 里按**修改时间**挑最新的，不按文件名里的轮数 ——
    续跑时轮数会从头再来一遍，时间不会。
    """
    def newest(kind: str) -> Path | None:
        cands = [p for p in weights_dir.iterdir()
                 if p.is_file() and weight_epoch(req["exp"], kind, p.name) is not None]
        # Prefer this run's exports. A resumed run that was already at its last
        # epoch trains nothing, so it keeps the newest earlier export.
        fresh = [p for p in cands if p.stat().st_mtime_ns >= started_ns]
        pool = fresh or cands
        return max(pool, key=lambda p: p.stat().st_mtime_ns) if pool else None

    sovits = newest("sovits")
    gpt = newest("gpt")
    if sovits is None or gpt is None:
        raise Fail("no_weight", "training finished but the weights are missing",
                   name="SoVITS/GPT")

    role_dir = Path(req["role_dir"])
    config_path = role_dir / "config.json"
    cfg = json.loads(config_path.read_text(encoding="utf-8")) if config_path.is_file() else {}
    if not isinstance(cfg, dict):
        raise ValueError("character config must be an object")
    (role_dir / "models").mkdir(parents=True, exist_ok=True)
    shutil.copy2(sovits, role_dir / "models" / "sovits.pth")
    shutil.copy2(gpt, role_dir / "models" / "gpt.ckpt")

    # 参考音频：合成必须要有参考，没有的话这个角色装上了也用不了。
    # 直接引用训练用的那份标注 —— 音频是同一批，路径按包格式改成相对。
    lists: list[dict] = []
    kept: list[str] = []
    if list_path is not None and list_path.is_file():
        ds = role_dir / "dataset"
        (ds / "audios").mkdir(parents=True, exist_ok=True)
        rows = parse_list(list_path)
        for r in rows:
            src = Path(r["abs"])
            if not src.is_file():
                continue
            dst = ds / "audios" / src.name
            if not dst.exists():
                try:
                    shutil.copy2(src, dst)
                except OSError:
                    continue
            kept.append(f"audios/{src.name}|{r['speaker']}|{r['lang']}|{r['text']}")
        if kept:
            name = f"{req['exp']}.list"
            (ds / name).write_text("\n".join(kept) + "\n", encoding="utf-8")
            # 语种码统一小写：`.list` 里社区习惯写 `JA` / `ZH`，而上游
            # `TTS_Config.v2_languages` 全是小写，合成时按大写去查是查不到的。
            lists = [{"file": f"dataset/{name}", "lang": rows[0]["lang"].strip().lower()}]

    cfg.setdefault("id", role_dir.name)
    cfg.setdefault("name", req["exp"])
    cfg.setdefault("author", "")
    cfg["version"] = req["version"]
    cfg["source"] = "trained"
    existing_lists = cfg.get("lists") if isinstance(cfg.get("lists"), list) else []
    updated_files = {item["file"] for item in lists}
    cfg["lists"] = [item for item in existing_lists if item.get("file") not in updated_files] + lists
    training = cfg.get("training") if isinstance(cfg.get("training"), dict) else {}
    training.update({"experiment": req["exp"], "weights_dir": str(weights_dir.resolve()),
                     "final": {"sovits": weight_epoch(req["exp"], "sovits", sovits.name),
                               "gpt": weight_epoch(req["exp"], "gpt", gpt.name)}})
    # Both installed files have just been replaced by this run's final exports.
    training.pop("selected", None)
    cfg["training"] = training
    config_path.write_text(
        json.dumps(cfg, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    return {
        "sovits": str(role_dir / "models" / "sovits.pth"),
        "gpt": str(role_dir / "models" / "gpt.ckpt"),
        "role_dir": str(role_dir),
        "role_id": role_dir.name,
        # 参考音频条数。一条都没有的角色装得上但合不出声，壳要能报出来。
        "refs": len(kept) if lists else 0,
    }


# ---------------------------------------------------------------------------

def main() -> int:
    _ensure_stdio_utf8()
    if len(sys.argv) in (5, 7) and sys.argv[1] == "--prepare":
        _, _, dataset, datasets_dir, device = sys.argv[:5]
        speaker = sys.argv[5] if len(sys.argv) == 7 else None
        lang = sys.argv[6] if len(sys.argv) == 7 else "auto"
        try:
            path = create_annotation(Path(dataset), Path(datasets_dir), device, speaker=speaker, lang=lang)
        except Fail as f:
            emit(phase="error", message_code=f.code, message=f.fallback, message_params=f.params)
            return 1
        except Exception as exc:
            emit(phase="error", message=str(exc))
            return 1
        emit(phase="done", path=str(path))
        return 0
    if len(sys.argv) < 2:
        emit(phase="error", message_code="train.usage",
             message="usage: train_worker.py <request.json>")
        return 2
    try:
        raw = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
    except Exception as exc:  # noqa: BLE001
        emit(phase="error", message_code="train.bad_request",
             message=f"cannot read the request file: {exc}",
             message_params={"error": str(exc)})
        return 2

    try:
        req = normalize(raw)
    except Fail as f:
        emit(phase="error", message_code=f.code, message=f.fallback,
             message_params=f.params)
        return 1
    _CURRENT.update(req)

    # 落点由壳算好传过来。以前是 worker 自己拼 `ROOT/logs/<exp>` —— 两边
    # 各拼一遍，改一处忘一处就会变成「壳去 A 找产物、worker 写在 B」。
    exp_dir = Path(req["exp_dir"])
    exp_dir.mkdir(parents=True, exist_ok=True)
    # 中转目录：上游的两个训练脚本各自把权重落在这里，收尾时再拼成角色。
    weights_dir = Path(req["output_dir"]) if req["output_dir"] else (exp_dir / "weights")
    weights_dir.mkdir(parents=True, exist_ok=True)
    global _TRAIN_LOG
    try:
        _TRAIN_LOG = open(exp_dir / "train.log", "a", encoding="utf-8",
                          errors="replace")
    except OSError:
        _TRAIN_LOG = None

    emit(phase="start")
    emit(phase="env", device=req["device"], version=req["version"],
         is_half=req["is_half"], exp_dir=str(exp_dir),
         weights_dir=str(weights_dir), python=sys.version.split()[0])

    started = time.time()
    started_ns = time.time_ns()
    try:
        list_path = stage_prepare(req, exp_dir)
        stage_format(req, list_path, exp_dir)
        stage_sovits(req, exp_dir, weights_dir)
        stage_gpt(req, exp_dir, weights_dir)
        weights = collect(req, weights_dir, list_path, started_ns=started_ns)
    except Fail as f:
        emit(phase="error", message_code=f.code, message=f.fallback,
             message_params=f.params)
        return 1
    except KeyboardInterrupt:
        emit(phase="error", message_code="train.cancelled", message="cancelled")
        return 1
    except Exception as exc:  # noqa: BLE001
        import traceback
        traceback.print_exc()
        emit(phase="error", message_code="train.train_failed",
             message=str(exc), message_params={"code": "1", "log": "logs"})
        return 1

    emit(phase="done", weights=weights, seconds=round(time.time() - started, 1))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except SystemExit:
        raise
    except Exception as e:  # noqa: BLE001
        import traceback

        traceback.print_exc()
        emit(phase="error", message_code="train.train_failed", message=str(e))
        raise SystemExit(1)
