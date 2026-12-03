"""Exercise restricted deserialization, rather than only checking source flags."""
import ast
import io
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
from tools.checkpoint_safety import load_checkpoint, UnsafeCheckpointError, SovitsCheckpointFile
import checkpoint_security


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

    def test_pickle_payload_never_runs_for_zip_or_legacy(self):
        with tempfile.TemporaryDirectory(dir=ROOT / "data") as tmp:
            marker = Path(tmp) / "executed"
            class Exploit:
                def __reduce__(self):
                    return eval, (f"open({str(marker)!r}, 'w').write('executed')",)
            for zip_format in (True, False):
                data = io.BytesIO()
                torch.save({"weight": Exploit()}, data, _use_new_zipfile_serialization=zip_format)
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

    def test_script_bootstrap_precedes_the_restricted_import(self):
        source = 'import sys\nsys.path.append("product-root")\nimport torch\ndef load(path):\n    return torch.load(path)\n'
        secured = checkpoint_security.secure_source(source)
        self.assertLess(secured.index('sys.path.append'), secured.index('from tools.checkpoint_safety'))
        self.assertLess(secured.index('from tools.checkpoint_safety'), secured.index('def load'))


if __name__ == "__main__":
    unittest.main()
