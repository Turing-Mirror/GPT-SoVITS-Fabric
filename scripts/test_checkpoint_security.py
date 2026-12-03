"""Exercise restricted deserialization, rather than only checking source flags."""
import ast
import io
import json
import pathlib
from collections import OrderedDict
from pathlib import Path
import sys
import tempfile
import types
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
PAYLOAD = ROOT / "app/src-tauri/engine-payload"
sys.path.insert(0, str(PAYLOAD))
import torch
from tools.checkpoint_safety import load_checkpoint, lightning_checkpoint_io, UnsafeCheckpointError, SovitsCheckpointFile
import checkpoint_security


class SavedPath:
    """Emit the real pathlib pickle recipe without constructing a foreign Path."""
    def __init__(self, constructor, *parts):
        self.constructor, self.parts = constructor, parts

    def __reduce__(self):
        return self.constructor, self.parts


class CheckpointSecurityTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        (ROOT / "data").mkdir(exist_ok=True)

    def test_observed_hparams_global_restores_only_data(self):
        module = types.ModuleType("utils")
        called = []
        module.HParams = type("HParams", (), {"__module__": "utils",
            "__setstate__": lambda self, state: called.append(state)})
        config = module.HParams(); config.version = "v2"
        data = io.BytesIO()
        with patch.dict(sys.modules, {"utils": module}):
            torch.save({"config": config, "weight": torch.ones(2)}, data)
            data.seek(0)
            actual = load_checkpoint(data)
        self.assertEqual(actual["config"], {"version": "v2"})
        self.assertEqual(called, [])

    def test_tensor_and_config_round_trip(self):
        data = io.BytesIO()
        expected = {"weight": {"embedding": torch.arange(6).reshape(2, 3)}, "config": {"version": "v5turbo"}}
        torch.save(expected, data)
        data.seek(0)
        actual = load_checkpoint(data, map_location="cpu")
        self.assertTrue(torch.equal(actual["weight"]["embedding"], expected["weight"]["embedding"]))
        self.assertEqual(actual["config"], expected["config"])

    def test_all_path_flavours_restore_as_strings_without_concrete_path_constructors(self):
        samples = [
            (pathlib.WindowsPath, ("C:\\", "saved", "windows.ckpt"), r"C:\saved\windows.ckpt"),
            (pathlib.PureWindowsPath, ("\\\\server\\share\\", "pure.ckpt"), r"\\server\share\pure.ckpt"),
            (pathlib.PosixPath, ("/", "saved", "posix.ckpt"), "/saved/posix.ckpt"),
            (pathlib.PurePosixPath, ("/", "saved", "pure.ckpt"), "/saved/pure.ckpt"),
        ]
        for zip_format in (True, False):
            data = io.BytesIO()
            mapping = OrderedDict((SavedPath(kind, *parts), [SavedPath(kind, *parts)]) for kind, parts, _ in samples)
            mapping._metadata = {"": {"version": 1}}
            torch.save({"callbacks": mapping, "paths": tuple(SavedPath(kind, *parts) for kind, parts, _ in samples),
                        "set": {SavedPath(kind, *parts) for kind, parts, _ in samples}, "weight": torch.arange(3)},
                       data, _use_new_zipfile_serialization=zip_format)
            data.seek(0)
            with patch.object(pathlib.WindowsPath, "__new__", side_effect=AssertionError("concrete WindowsPath executed")), \
                 patch.object(pathlib.PosixPath, "__new__", side_effect=AssertionError("concrete PosixPath executed")):
                actual = load_checkpoint(data, map_location="cpu")
            expected = tuple(value for _, _, value in samples)
            self.assertEqual(actual["paths"], expected)
            self.assertEqual(actual["set"], set(expected))
            self.assertEqual(list(actual["callbacks"]), list(expected))
            self.assertIsInstance(actual["callbacks"], OrderedDict)
            self.assertEqual(actual["callbacks"]._metadata, {"": {"version": 1}})
            self.assertTrue(all(type(value) is str for value in actual["paths"]))
            self.assertTrue(torch.equal(actual["weight"], torch.arange(3)))

    def test_lightning_checkpoint_io_normalizes_paths_and_forces_restricted_load(self):
        with tempfile.TemporaryDirectory(dir=ROOT / "data") as tmp:
            path = Path(tmp) / "resume.ckpt"
            torch.save({"callbacks": {"dirpath": SavedPath(pathlib.WindowsPath, "C:\\", "train")}, "weight": torch.ones(2)}, path)
            plugin = lightning_checkpoint_io()
            with patch("torch.load", wraps=torch.load) as loader:
                actual = plugin.load_checkpoint(path, weights_only=False)
            self.assertEqual(actual["callbacks"]["dirpath"], r"C:\train")
            self.assertIs(loader.call_args.kwargs["weights_only"], True)
            self.assertEqual(loader.call_args.kwargs["map_location"], "cpu")

    def test_real_lightning_training_resumes_with_cross_platform_paths(self):
        import pytorch_lightning as pl
        from torch.utils.data import DataLoader, TensorDataset

        class TinyModel(pl.LightningModule):
            def __init__(self):
                super().__init__()
                self.layer = torch.nn.Linear(1, 1)
                self.restored = None
            def training_step(self, batch, batch_idx):
                return self.layer(batch[0]).square().mean()
            def configure_optimizers(self):
                return torch.optim.Adam(self.parameters(), lr=0.01)
            def on_save_checkpoint(self, checkpoint):
                checkpoint["platform_paths"] = {
                    kind.__name__: SavedPath(kind, *parts) for kind, parts in [
                        (pathlib.WindowsPath, ("C:\\", "train")), (pathlib.PureWindowsPath, ("D:\\", "train")),
                        (pathlib.PosixPath, ("/", "train")), (pathlib.PurePosixPath, ("/", "other")),
                    ]
                }
            def on_load_checkpoint(self, checkpoint):
                self.restored = checkpoint["platform_paths"]

        with tempfile.TemporaryDirectory(dir=ROOT / "data") as tmp:
            def trainer(steps):
                return pl.Trainer(accelerator="cpu", devices=1, max_steps=steps, logger=False,
                                  enable_checkpointing=False, enable_progress_bar=False, enable_model_summary=False,
                                  default_root_dir=tmp, plugins=[lightning_checkpoint_io()])
            loader = DataLoader(TensorDataset(torch.ones(2, 1)), batch_size=2)
            first = trainer(1)
            first.fit(TinyModel(), loader, weights_only=True)
            path = Path(tmp) / "resume.ckpt"
            first.save_checkpoint(path, weights_only=False)
            restored = TinyModel()
            resumed = trainer(2)
            resumed.fit(restored, loader, ckpt_path=path, weights_only=True)
            self.assertEqual(first.global_step, 1)
            self.assertEqual(resumed.global_step, 2)
            self.assertEqual(restored.restored, {"WindowsPath": r"C:\train", "PureWindowsPath": r"D:\train",
                                                 "PosixPath": "/train", "PurePosixPath": "/other"})
            self.assertTrue(all(type(value) is str for value in restored.restored.values()))
            print(json.dumps({"probe": "lightning-resume", "step_before": first.global_step,
                              "step_after": resumed.global_step, "path_strings": len(restored.restored)}))

    def test_pickle_payload_never_runs_for_zip_or_legacy(self):
        with tempfile.TemporaryDirectory(dir=ROOT / "data") as tmp:
            marker = Path(tmp) / "executed"
            class Exploit:
                def __reduce__(self):
                    return eval, (f"open({str(marker)!r}, 'w').write('executed')",)
            for zip_format in (True, False):
                data = io.BytesIO()
                torch.save({"path": SavedPath(pathlib.WindowsPath, "C:\\", "safe"), "weight": Exploit()}, data,
                           _use_new_zipfile_serialization=zip_format)
                data.seek(0)
                with self.assertRaises(UnsafeCheckpointError):
                    load_checkpoint(data, weights_only=False)
                self.assertFalse(marker.exists())

    def test_version_prefixed_sovits_uses_same_policy(self):
        with tempfile.TemporaryDirectory(dir=ROOT / "data") as tmp:
            data = io.BytesIO()
            torch.save({"weight": torch.ones(2)}, data)
            path = Path(tmp) / "sovits.pth"
            path.write_bytes(b"08" + data.getvalue()[2:])
            with SovitsCheckpointFile(path.open("rb", buffering=0)) as file:
                self.assertTrue(torch.equal(load_checkpoint(file)["weight"], torch.ones(2)))

    def test_production_sovits_entry_rejects_pickle_and_loads_tensors(self):
        source = ast.parse((PAYLOAD / "GPT_SoVITS/process_ckpt.py").read_text(encoding="utf-8"))
        function = next(n for n in source.body if isinstance(n, ast.FunctionDef) and n.name == "load_sovits_new")
        namespace = {"safe_torch_load": load_checkpoint, "SovitsCheckpointFile": SovitsCheckpointFile, "BytesIO": io.BytesIO}
        exec(compile(ast.Module(body=[function], type_ignores=[]), "process_ckpt.py", "exec"), namespace)
        with tempfile.TemporaryDirectory(dir=ROOT / "data") as tmp:
            marker = Path(tmp) / "executed"
            class Exploit:
                def __reduce__(self): return eval, (f"open({str(marker)!r}, 'w').write('bad')",)
            path = Path(tmp) / "model.pth"
            for head in (b"PK", b"08"):
                data = io.BytesIO(); torch.save({"weight": Exploit()}, data)
                path.write_bytes(head + data.getvalue()[2:])
                with self.assertRaises(UnsafeCheckpointError): namespace["load_sovits_new"](path)
                self.assertFalse(marker.exists())
                data = io.BytesIO(); torch.save({"weight": torch.ones(2)}, data)
                path.write_bytes(head + data.getvalue()[2:])
                self.assertTrue(torch.equal(namespace["load_sovits_new"](path)["weight"], torch.ones(2)))

    def test_old_torch_api_fails_without_retry(self):
        with patch("torch.load", side_effect=TypeError("weights_only unavailable")) as loader:
            with self.assertRaises(UnsafeCheckpointError):
                load_checkpoint(io.BytesIO())
            self.assertEqual(loader.call_count, 1)
            self.assertIs(loader.call_args.kwargs["weights_only"], True)

    def test_payload_has_no_direct_loader_bypass(self):
        self.assertEqual(checkpoint_security.check(PAYLOAD), [])

    def test_vendor_patch_is_repeatable(self):
        source = '"""model"""\nfrom __future__ import annotations\nimport torch\nx = torch.load(path, weights_only=False)\n'
        secured = checkpoint_security.secure_source(source)
        self.assertEqual(checkpoint_security.secure_source(secured), secured)
        ast.parse(secured)
        self.assertIn("safe_torch_load(path, weights_only=True)", secured)

    def test_vendor_patch_keeps_lightning_resume_on_the_restricted_io_plugin(self):
        source = 'from pytorch_lightning import Trainer\ndef main():\n    trainer = Trainer(\n        max_epochs=2,\n    )\n'
        with tempfile.TemporaryDirectory(dir=ROOT / "data") as tmp:
            root = Path(tmp)
            path = root / "GPT_SoVITS/s1_train.py"
            path.parent.mkdir()
            path.write_text(source, encoding="utf-8")
            checkpoint_security.apply(root)
            secured = path.read_bytes()
            checkpoint_security.apply(root)
            self.assertEqual(path.read_bytes(), secured)
            self.assertEqual(checkpoint_security.check(root), [])
            self.assertIn(b"plugins=[lightning_checkpoint_io()]", secured)
            self.assertIn(b"from tools.checkpoint_safety import lightning_checkpoint_io", secured)

    def test_script_bootstrap_precedes_the_restricted_import(self):
        source = 'import sys\nsys.path.append("product-root")\nimport torch\ndef load(path):\n    return torch.load(path)\n'
        secured = checkpoint_security.secure_source(source)
        self.assertLess(secured.index('sys.path.append'), secured.index('from tools.checkpoint_safety'))
        self.assertLess(secured.index('from tools.checkpoint_safety'), secured.index('def load'))


if __name__ == "__main__":
    unittest.main()
