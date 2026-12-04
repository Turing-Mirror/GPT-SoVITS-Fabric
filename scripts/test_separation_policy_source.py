"""Lightweight source-policy tests; model operations belong on Colab."""
import ast
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import checkpoint_security as policy


class SeparationSourceTests(unittest.TestCase):
    def test_git_baseline_uses_the_payload_path_from_repository_root(self):
        from dev import separation_compat as helper
        from types import SimpleNamespace
        args = SimpleNamespace(baseline_dir=None)
        with patch.object(helper.subprocess, "check_output", return_value=b"source") as command:
            self.assertEqual(helper.baseline_source(args, "commit", "tools/uvr5/vr.py"), b"source")
        command.assert_called_once_with(
            ["git", "show", "commit:app/src-tauri/engine-payload/tools/uvr5/vr.py"], cwd=helper.REPO_ROOT)

    def test_vendor_refresh_retains_the_separation_kind(self):
        source = 'import torch\nx = torch.load(path, map_location="cpu", weights_only=False)\n'
        safe = policy.secure_separation_source(policy.secure_source(source))
        call = next(node for node in ast.walk(ast.parse(safe)) if isinstance(node, ast.Call))
        values = {keyword.arg: ast.literal_eval(keyword.value) for keyword in call.keywords}
        self.assertEqual(values, {"map_location": "cpu", "weights_only": True, "checkpoint_kind": "separation"})
        self.assertEqual(policy.secure_separation_source(safe), safe)

    def test_multiline_trailing_comma_and_nested_calls_remain_valid(self):
        for expression in ['load()', 'load(\n path,\n)', 'load(load(path), map_location="cpu",)']:
            source = 'from tools.checkpoint_safety import load_checkpoint as load\nx = ' + expression
            actual = policy.secure_separation_source(source)
            calls = [node for node in ast.walk(ast.parse(actual)) if isinstance(node, ast.Call)]
            self.assertTrue(all(any(k.arg == "checkpoint_kind" and k.value.value == "separation" for k in call.keywords) for call in calls))

    def test_apply_is_scoped_and_repeatable(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            uvr = root / "tools/uvr5/model.py"
            voice = root / "GPT_SoVITS/model.py"
            spectrum = root / policy.UVR_SPECTRUM
            for file in (uvr, voice):
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text('import torch\nx = torch.load(path)\n', encoding="utf-8")
            spectrum.parent.mkdir(parents=True, exist_ok=True)
            spectrum.write_text('def cmb_spectrogram_to_wave():\n    spec_s = np.ndarray(shape=(2, 5, 8), dtype=complex)\n', encoding="utf-8")
            self.assertTrue(any("uninitialized spectrum" in problem for problem in policy.check(root)))
            policy.apply(root)
            self.assertIn('checkpoint_kind="separation"', uvr.read_text())
            self.assertNotIn("checkpoint_kind", voice.read_text())
            self.assertIn("np.zeros(", spectrum.read_text())
            before = uvr.read_bytes(), voice.read_bytes(), spectrum.read_bytes()
            policy.apply(root)
            self.assertEqual(before, (uvr.read_bytes(), voice.read_bytes(), spectrum.read_bytes()))
            self.assertEqual(policy.check(root), [])
