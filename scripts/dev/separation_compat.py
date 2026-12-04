"""Compare catalog models on Colab with the shipped Runtime's Python/PyTorch.

Downloads, probes and real separations must run on Colab, not the owner's PC.
The baseline directory contains exact sources exported with git show.
"""
from __future__ import annotations

import argparse
import ast
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor, as_completed
import json
import gc
import pickletools
import random
import os
import shutil
import subprocess
from pathlib import Path
import sys
import time
from types import ModuleType
import zipfile

REPO_ROOT = Path(__file__).resolve().parents[2]
ROOT = REPO_ROOT / "app/src-tauri/engine-payload"
for directory in (ROOT, ROOT / "tools"):
    sys.path.insert(0, str(directory))


def write_json(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".tmp")
    temporary.write_text(json.dumps(value, ensure_ascii=False, indent=2), encoding="utf-8")
    temporary.replace(path)


DEFAULT_CONFIRM_MODELS = (
    "apollo_model.ckpt", "Apollo_LQ_MP3_restoration.ckpt", "checkpoint-cmn_state_dict.ckpt",
    "model_bandit_plus_dnr_sdr_11.47.ckpt", "model_mel_band_roformer_experimental_ep_53_sdr_5.1235.ckpt",
    "bs_mega_53stem_hh_mvsep.ckpt", "model_htdemucs_ep_21_sdr_13.6970.ckpt",
    "model_scnet_ep_30_sdr_15.1291.ckpt", "demucs48_hq-28a1282c.th", "0d19c1c6-0f06f20e.th",
    "75fc33f5-1941ce65.th", "tasnet.th", "UVR-DeNoise-Lite.pth", "4_HP-Vocal-UVR.pth",
    "bs_roformer_voc_hyperacev2.ckpt", "2_HP-UVR.pth", "UVR-De-Echo-Normal.pth",
    "model_bs_roformer_ep_317_sdr_12.9755.ckpt",
    "model_mel_band_roformer_ep_3005_sdr_11.4360.ckpt",
)


def inventory(args):
    """Reuse RVC's full inventory; confirm architectures without repeating its run."""
    if args.rvc_inventory is None:
        raise ValueError("Pass the final RVC inventory with --rvc-inventory")
    inherited = json.loads(args.rvc_inventory.read_text(encoding="utf-8"))
    catalog = json.loads((ROOT / "tools/pymss/resources/model_catalog.json").read_text(encoding="utf-8"))["models"]
    previous = {row["relpath"]: row for row in inherited["models"]}
    files_by_path = {row["path"]: row for row in inherited["files"]}
    index = json.loads((args.cache / "source-index.json").read_text(encoding="utf-8"))
    selected = set(args.models or DEFAULT_CONFIRM_MODELS)
    rows, files = [], {}
    for model in catalog:
        before = previous[model["relpath"]]
        for key, value in model.items():
            if before.get(key) != value:
                raise ValueError(f"RVC catalog differs: {model['relpath']} {key}")
        row = dict(before, selected=model["name"] in selected, rvc_selected=before["selected"])
        row["selection"] = ["GSV architecture/loader confirmation; RVC full probe reused"] if row["selected"] else []
        row["skip_reason"] = "" if row["selected"] else "GSV section reuses RVC's full probe; not downloaded or re-probed"
        rows.append(row)
        if row["selected"]:
            for rel in filter(None, [row["relpath"], row.get("config_relpath"), *row.get("auxiliary_relpaths", [])]):
                metadata = index[rel]
                files[rel] = files_by_path.get(rel, {"path": rel, "size": metadata["Size"], "sha256": metadata["Sha256"]})
    if selected - {row["name"] for row in rows}:
        raise ValueError("Unknown confirmation model names")
    result = dict(inherited, models=rows, files=list(files.values()), selected_count=sum(row["selected"] for row in rows),
                  inherited_inventory=str(args.rvc_inventory))
    write_json(args.cache / "gsv-inventory.json", result)
    print("Catalog", len(rows), "confirmation models", result["selected_count"], "files", len(files),
          "download bytes", sum(row["size"] or 0 for row in files.values()))


def download(args):
    from pymss.model_download import _already_valid, _download_file, remote_url
    data = json.loads((args.cache / "gsv-inventory.json").read_text(encoding="utf-8"))
    results = {}
    destination = args.cache / "pymss"

    def one(row):
        path = destination / row["path"]
        started = time.monotonic()
        if _already_valid(path, row["size"], row["sha256"]):
            return {**row, "ok": True, "cached": True, "seconds": 0}
        errors = []
        for source in args.sources:
            try:
                _download_file(remote_url(row["path"], source), path,
                               expected_size=row["size"], expected_sha256=row["sha256"], timeout=args.timeout)
                return {**row, "ok": True, "source": source, "seconds": time.monotonic() - started}
            except Exception as error:
                errors.append(f"{source}: {type(error).__name__}: {error}")
        return {**row, "ok": False, "errors": errors, "seconds": time.monotonic() - started}

    with ThreadPoolExecutor(max_workers=args.workers) as pool:
        pending = [pool.submit(one, row) for row in data["files"]]
        for future in as_completed(pending):
            result = future.result()
            results[result["path"]] = result
            write_json(args.cache / "gsv-downloads.json", list(results.values()))
            print("DOWNLOAD", len(results), "/", len(pending), result["ok"], result["path"], flush=True)
    return int(any(not row["ok"] for row in results.values()))


def baseline_source(args, ref, file):
    if args.baseline_dir:
        return (args.baseline_dir / ref / file).read_bytes()
    relative = (ROOT.relative_to(REPO_ROOT) / file).as_posix()
    return subprocess.check_output(["git", "show", f"{ref}:{relative}"], cwd=REPO_ROOT)


def before_loaders(args):
    """Execute the exact pre-v1 loader definitions in memory, never on disk."""
    import os
    import torch
    from pymss.modules.vocal_remover import vr_separator
    os.environ.pop("TORCH_FORCE_WEIGHTS_ONLY_LOAD", None)
    old_ref = args.pre_v1_ref

    def definitions(file, names, namespace):
        code = baseline_source(args, old_ref, file)
        tree = ast.parse(code)
        nodes = [node for node in tree.body if isinstance(node, (ast.FunctionDef, ast.ClassDef)) and node.name in names]
        exec(compile(ast.Module(body=nodes, type_ignores=[]), f"{old_ref}:{file}", "exec"), namespace)
        return namespace

    namespace = definitions("tools/pymss/separator.py",
        {"_install_demucs_pickle_stubs", "_restore_modules", "_unwrap_state_dict", "_apollo_state_dict_path", "_load_state_dict"},
        {"torch": torch, "os": os, "sys": sys, "types": __import__("types")})
    module = ModuleType("pymss_core.modules._compat_before_legacy_demucs")
    module.__package__ = "pymss_core.modules"
    module.__file__ = str(ROOT / "tools/pymss_core/modules/legacy_demucs.py")
    source = baseline_source(args, old_ref, "tools/pymss_core/modules/legacy_demucs.py")
    exec(compile(source, module.__file__, "exec"), module.__dict__)

    source = ast.parse(baseline_source(args, old_ref, "tools/pymss/modules/vocal_remover/vr_separator.py"))
    klass = next(node for node in source.body if isinstance(node, ast.ClassDef) and node.name == "VRSeparator")
    function = next(node for node in klass.body if isinstance(node, ast.FunctionDef) and node.name == "load_model")
    vr_namespace = dict(vr_separator.__dict__)
    exec(compile(ast.Module(body=[function], type_ignores=[]), "before_vr.py", "exec"), vr_namespace)
    vr_separator.VRSeparator.load_model = vr_namespace["load_model"]
    return namespace["_load_state_dict"], module._load_raw_checkpoint


def inspect_globals(path, limit):
    globals_ = set()
    protocols = set()

    def scan(source):
        for opcode, argument, _ in pickletools.genops(source):
            if opcode.name == "GLOBAL":
                globals_.add(argument.replace(" ", ".", 1))
            elif opcode.name == "PROTO":
                protocols.add(argument)
            elif opcode.name in {"STACK_GLOBAL", "EXT1", "EXT2", "EXT4"}:
                globals_.add("OPCODE:" + opcode.name)

    if zipfile.is_zipfile(path):
        with zipfile.ZipFile(path) as archive:
            for name in archive.namelist():
                if name.endswith("data.pkl"):
                    with archive.open(name) as source:
                        data = source.read(limit + 1)
                    if len(data) > limit:
                        raise ValueError("pickle metadata exceeds diagnostic limit")
                    scan(data)
    else:
        with path.open("rb") as source:
            for _ in range(5):
                scan(source)
                if source.tell() > limit:
                    raise ValueError("pickle metadata exceeds diagnostic limit")
    return {"globals": sorted(globals_), "protocols": sorted(protocols)}


def install_gsv_policy(args):
    from tools import checkpoint_safety
    if args.label.startswith("safe-before"):
        module = ModuleType("gsv_checkpoint_before")
        exec(compile(baseline_source(args, args.safe_before_ref, "tools/checkpoint_safety.py"),
                     "gsv_checkpoint_before.py", "exec"), module.__dict__)
        def before(file, *positional, **kwargs):
            kwargs.pop("checkpoint_kind", None)
            return module.load_checkpoint(file, *positional, **kwargs)
        checkpoint_safety.load_checkpoint = before


def configure_torch(args):
    import torch
    torch.set_num_threads(args.threads)
    torch.backends.cudnn.benchmark = False
    torch.backends.cudnn.deterministic = True
    if args.deterministic_cpu:
        torch.backends.mkldnn.enabled = False
        torch.use_deterministic_algorithms(True)


def probe(args):
    import torch
    from pymss import separator
    from pymss_core.modules import legacy_demucs
    from pymss_core import checkpoint
    from pymss.model_registry import create_separator
    configure_torch(args)
    core_loader = checkpoint.load_state_dict
    if args.label.startswith("pre-v1"):
        state_loader, legacy_loader = before_loaders(args)
        separator._load_state_dict, legacy_demucs._load_raw_checkpoint = state_loader, legacy_loader
        if args.loader == "core":
            module = ModuleType("rvc_core_before")
            source = baseline_source(args, args.pre_v1_ref, "tools/pymss_core/checkpoint.py")
            exec(compile(source, "core_before.py", "exec"), module.__dict__)
            core_loader = module.load_state_dict
    else:
        install_gsv_policy(args)
        state_loader, legacy_loader = separator._load_state_dict, legacy_demucs._load_raw_checkpoint
    data = json.loads((args.cache / "gsv-inventory.json").read_text(encoding="utf-8"))
    output = args.cache / ("gsv-probe-" + args.label + ".json")
    results = json.loads(output.read_text(encoding="utf-8")) if output.exists() else {}
    if args.retry_failures:
        results = {key: row for key, row in results.items() if row["ok"]}
    while True:
        progressed = False
        for row in data["models"]:
            if not row["selected"] or row["relpath"] in results:
                continue
            if args.models and row["name"] not in args.models:
                continue
            files = [row["relpath"], row.get("config_relpath", ""), *row.get("auxiliary_relpaths", [])]
            if not all((args.cache / "pymss" / name).is_file() for name in filter(None, files)):
                continue
            path = args.cache / "pymss" / row["relpath"]
            if args.raw_apollo and row["model_type"] == "apollo":
                path = original_apollo(args.cache, path)
            result = {"name": row["name"], "path": row["relpath"], "bytes": path.stat().st_size,
                      "loader": "pymss_core.checkpoint.load_state_dict" if args.loader == "core" else row["loader"],
                      "architecture": row["architecture"], "format": row["format"]}
            started = time.monotonic()
            try:
                result.update(inspect_globals(path, args.pickle_limit_bytes))
                if args.loader == "core":
                    state = core_loader(path, model_type=row["model_type"], map_location="cpu")
                    result["type"] = type(state).__name__
                    result["keys"] = list(state)[:12] if isinstance(state, dict) else []
                    del state
                elif row["model_type"] == "vr" or args.build:
                    constructor = separator_for(row, args, args.cache / "probe-outputs")
                    with constructor as model:
                        result["type"] = type(model.model).__name__
                        result["network_type"] = type(getattr(model.model, "model_run", model.model)).__name__
                else:
                    state = legacy_loader(path) if row["model_type"] in {"legacy_demucs", "legacy_tasnet"} else state_loader(row["model_type"], str(path), "cpu")
                    result["type"] = type(state).__name__
                    result["keys"] = list(state)[:12] if isinstance(state, dict) else []
                    del state
                result["ok"] = True
            except Exception as error:
                result.update(ok=False, error=f"{type(error).__name__}: {error}")
            result["seconds"] = time.monotonic() - started
            results[row["relpath"]] = result
            write_json(output, results)
            print("PROBE", args.label, len(results), "/", data["selected_count"], result["ok"], row["name"], flush=True)
            gc.collect()
            progressed = True
        target_count = sum(row["selected"] and (not args.models or row["name"] in args.models) for row in data["models"])
        if not args.watch or len(results) == target_count:
            break
        if not progressed:
            time.sleep(args.poll_seconds)
    return int(any(not result["ok"] for result in results.values()))


def original_apollo(cache, path):
    # Same bytes, without an adjacent pre-converted sidecar: a migrated file.
    destination = cache / "originals" / "apollo" / path.name
    destination.parent.mkdir(parents=True, exist_ok=True)
    if not destination.exists():
        try:
            os.link(path, destination)
        except OSError:
            shutil.copyfile(path, destination)
    return destination


def separator_for(row, args, output):
    from pymss.model_registry import create_separator
    if args.raw_apollo and row["model_type"] == "apollo":
        from pymss.separator import MSSeparator
        return MSSeparator(row["model_type"], str(original_apollo(args.cache, args.cache / "pymss" / row["relpath"])),
                           config_path=str(args.cache / "pymss" / row["config_relpath"]),
                           device=args.device, store_dirs=str(output), inference_params={"shifts": 0})
    return create_separator(row["name"], model_dir=args.cache / "pymss", device=args.device,
                            store_dirs=str(output), inference_params={"shifts": 0})


def separate(args):
    import numpy as np
    import soundfile as sf
    import torch
    from pymss import separator
    from pymss.model_registry import create_separator
    from pymss_core.modules import legacy_demucs
    configure_torch(args)
    if args.label.startswith("pre-v1"):
        separator._load_state_dict, legacy_demucs._load_raw_checkpoint = before_loaders(args)
    else:
        install_gsv_policy(args)
    data = json.loads((args.cache / "gsv-inventory.json").read_text(encoding="utf-8"))
    output = args.cache / ("gsv-separate-" + args.label + ".json")
    results = json.loads(output.read_text(encoding="utf-8")) if output.exists() else {}
    if args.retry_failures:
        results = {key: row for key, row in results.items() if row["ok"]}
    fixture = args.cache / "clip.wav"
    if not fixture.exists():
        with sf.SoundFile(str(args.input)) as source:
            audio = source.read(round(source.samplerate * args.seconds), dtype="float32", always_2d=True)
            sr = source.samplerate
        if audio.shape[1] == 1:
            audio = np.repeat(audio, 2, axis=1)
        sf.write(str(fixture), audio, sr, subtype="FLOAT")
    for row in data["models"]:
        if row["name"] not in args.models or row["relpath"] in results:
            continue
        random.seed(args.seed)
        np.random.seed(args.seed)
        torch.manual_seed(args.seed)
        result = {"name": row["name"], "architecture": row["architecture"], "device": args.device, "outputs": []}
        started = time.monotonic()
        try:
            target = args.cache / "separations" / args.label / Path(row["name"]).stem
            with separator_for(row, args, target) as model:
                result["model_class"] = type(model.model).__name__
                paths = []
                model.output_callback = lambda path, stem: paths.append((Path(path), stem))
                model.process_folder(str(fixture))
            for path, stem in paths:
                audio, sr = sf.read(str(path), dtype="float32", always_2d=True)
                result["outputs"].append({"path": str(path), "stem": stem, "sample_rate": sr,
                                          "frames": len(audio), "channels": audio.shape[1],
                                          "finite": bool(np.isfinite(audio).all()),
                                          "rms": float(np.sqrt(np.mean(audio ** 2))),
                                          "peak": float(np.max(np.abs(audio)))})
            result["ok"] = bool(paths) and all(item["finite"] and item["frames"] for item in result["outputs"])
            if not paths:
                result["error"] = "separator produced no output; see the product log"
        except Exception as error:
            import traceback
            traceback.print_exc()
            result.update(ok=False, error=f"{type(error).__name__}: {error}")
        result["seconds"] = time.monotonic() - started
        results[row["relpath"]] = result
        write_json(output, results)
        print("SEPARATE", args.label, result["ok"], row["name"], result["seconds"], flush=True)
        gc.collect()
    return int(any(not result["ok"] for result in results.values()))


UVR_CASES = (
    ("VR", "2_HP-UVR.pth"), ("DeEcho", "UVR-De-Echo-Normal.pth"),
    ("BSRoformer", "model_bs_roformer_ep_317_sdr_12.9755.ckpt"),
    ("MelBandRoformer", "model_mel_band_roformer_ep_3005_sdr_11.4360.ckpt"),
)


def uvr(args):
    """Exercise GSV's original UVR entries, including their actual audio writers."""
    import numpy as np
    import soundfile as sf
    import torch
    # The original webui.py starts with this script directory on sys.path.
    sys.path.insert(0, str(ROOT / "tools/uvr5"))
    from tools.uvr5 import vr, bsroformer
    if args.label.startswith("pre-v1"):
        os.environ.pop("TORCH_FORCE_WEIGHTS_ONLY_LOAD", None)
        modules = []
        for current in (vr, bsroformer):
            module = ModuleType("gsv_uvr_before_" + current.__name__.rsplit(".", 1)[-1])
            module.__file__ = current.__file__
            module.__package__ = "tools.uvr5"
            relative = "tools/uvr5/" + Path(current.__file__).name
            exec(compile(baseline_source(args, args.pre_v1_ref, relative), current.__file__, "exec"), module.__dict__)
            modules.append(module)
        vr, bsroformer = modules
    else:
        install_gsv_policy(args)
        from tools.checkpoint_safety import load_checkpoint
        vr.safe_torch_load = bsroformer.safe_torch_load = load_checkpoint
    configure_torch(args)
    inventory_ = json.loads((args.cache / "gsv-inventory.json").read_text(encoding="utf-8"))
    models = {row["name"]: row for row in inventory_["models"]}
    mode = "separate" if args.command == "uvr-separate" else "probe"
    results = {}
    for kind, name in UVR_CASES:
        if args.models and name not in args.models:
            continue
        row = models[name]
        path = args.cache / "pymss" / row["relpath"]
        result = {"name": name, "architecture": kind, "device": args.device, "loader": "tools.uvr5", "bytes": path.stat().st_size,
                  "format": ".pth" if path.suffix == ".pth" else ".ckpt", "outputs": []}
        started = time.monotonic()
        random.seed(args.seed); np.random.seed(args.seed); torch.manual_seed(args.seed)
        model = None
        try:
            result.update(inspect_globals(path, args.pickle_limit_bytes))
            if kind == "VR":
                model = vr.AudioPre(args.aggression, str(path), args.device, False)
            elif kind == "DeEcho":
                model = vr.AudioPreDeEcho(args.aggression, str(path), args.device, False)
            else:
                # These exact ep_317/ep_3005 names are documented by GSV's
                # shipped get_default_config. Reproduce a model-only import:
                # same bytes, no transformed sidecar or hand-edited YAML.
                original = args.cache / "originals" / "uvr" / path.name
                original.parent.mkdir(parents=True, exist_ok=True)
                if not original.exists():
                    try: os.link(path, original)
                    except OSError: shutil.copyfile(path, original)
                model = bsroformer.Roformer_Loader(str(original), str(original.with_suffix(".yaml")), args.device, False)
            result["model_class"] = type(model.model).__name__
            if mode == "separate":
                target = args.cache / "separations" / ("uvr-" + args.label) / kind
                (target / "instrumental").mkdir(parents=True, exist_ok=True)
                (target / "vocals").mkdir(parents=True, exist_ok=True)
                model._path_audio_(str(args.cache / "clip.wav"), str(target / "instrumental"), str(target / "vocals"), "wav")
                for output in sorted(target.rglob("*.wav")):
                    audio, sr = sf.read(output, dtype="float32", always_2d=True)
                    result["outputs"].append({"path": str(output), "stem": output.relative_to(target).as_posix(),
                        "sample_rate": sr, "frames": len(audio), "channels": audio.shape[1], "finite": bool(np.isfinite(audio).all()),
                        "rms": float(np.sqrt(np.mean(audio ** 2))), "peak": float(np.max(np.abs(audio)))})
                if not result["outputs"]:
                    raise ValueError("UVR produced no output")
            result["ok"] = all(output["finite"] and output["frames"] for output in result["outputs"])
        except Exception as error:
            import traceback
            traceback.print_exc()
            result.update(ok=False, error=f"{type(error).__name__}: {error}")
        finally:
            del model
            gc.collect()
            if torch.cuda.is_available(): torch.cuda.empty_cache()
        result["seconds"] = time.monotonic() - started
        results[kind] = result
        write_json(args.cache / f"gsv-uvr-{mode}-{args.label}.json", results)
        print("UVR", mode, args.label, kind, result["ok"], flush=True)
    return int(any(not row["ok"] for row in results.values()))


def compare(args):
    import numpy as np
    import soundfile as sf
    prefix = "gsv-uvr" if args.uvr else "gsv"
    before = json.loads((args.cache / (prefix + "-separate-pre-v1.json")).read_text(encoding="utf-8"))
    after = json.loads((args.cache / (prefix + "-separate-safe-after.json")).read_text(encoding="utf-8"))
    results = {}
    for path, result in after.items():
        old = before.get(path, {})
        row = {"name": result["name"], "before_ok": old.get("ok", False), "after_ok": result["ok"]}
        if row["before_ok"] and row["after_ok"]:
            outputs = {item["stem"]: item for item in old["outputs"]}
            if set(outputs) != {item["stem"] for item in result["outputs"]}:
                raise ValueError(f"output stems differ for {result['name']}")
            differences = []
            for output in result["outputs"]:
                reference = outputs[output["stem"]]
                left, sr1 = sf.read(reference["path"], dtype="float32", always_2d=True)
                right, sr2 = sf.read(output["path"], dtype="float32", always_2d=True)
                if sr1 != sr2 or left.shape != right.shape:
                    raise ValueError(f"output geometry differs for {result['name']}")
                differences.append(float(np.max(np.abs(left - right))))
            row["stems"] = len(differences)
            row["max_abs_difference"] = max(differences)
            row["bit_identical_samples"] = row["max_abs_difference"] == 0
        results[path] = row
        print(row, flush=True)
    write_json(args.cache / (prefix + "-comparison.json"), results)
    return int(not results or any(not row["before_ok"] or not row["after_ok"]
                                 or not row.get("max_abs_difference", float("inf")) <= args.max_abs_difference
                                 for row in results.values()))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("inventory", "download", "probe", "separate", "compare", "uvr-probe", "uvr-separate"))
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--all-budget-gb", type=int, default=40)
    parser.add_argument("--samples-per-group", type=int, default=2)
    parser.add_argument("--workers", type=int, default=3)
    parser.add_argument("--timeout", type=int, default=60)
    parser.add_argument("--sources", nargs="+", default=["modelscope", "huggingface", "hf-mirror"])
    parser.add_argument("--label", default="safe-after")
    parser.add_argument("--loader", choices=("product", "core"), default="product")
    parser.add_argument("--watch", action="store_true")
    parser.add_argument("--poll-seconds", type=float, default=5)
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--device", choices=("cpu", "cuda"), default="cpu")
    parser.add_argument("--deterministic-cpu", action="store_true", help="Disable MKLDNN for strict original-UVR CPU comparisons")
    parser.add_argument("--aggression", type=int, default=10)
    parser.add_argument("--max-abs-difference", type=float, default=0.0)
    parser.add_argument("--rvc-inventory", type=Path)
    parser.add_argument("--uvr", action="store_true", help="Compare the original GSV UVR writers")
    parser.add_argument("--pickle-limit-bytes", type=int, default=64 * 1024 * 1024)
    parser.add_argument("--models", nargs="+", default=[])
    parser.add_argument("--input", type=Path)
    parser.add_argument("--seconds", type=float, default=2)
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--retry-failures", action="store_true")
    parser.add_argument("--build", action="store_true")
    parser.add_argument("--safe-before-ref", default="safe-before")
    parser.add_argument("--pre-v1-ref", default="pre-v1")
    parser.add_argument("--baseline-dir", type=Path, help="Git-exported baseline sources for a remote copy without .git")
    parser.add_argument("--raw-apollo", action="store_true")
    args = parser.parse_args()
    args.cache = args.cache.resolve()
    return {"inventory": inventory, "download": download, "probe": probe, "separate": separate, "compare": compare,
            "uvr-probe": uvr, "uvr-separate": uvr}[args.command](args)


if __name__ == "__main__":
    raise SystemExit(main())
