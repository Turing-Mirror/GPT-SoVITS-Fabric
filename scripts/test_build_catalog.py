"""Catalog mirror compilation; fixtures never touch a release repository."""
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("gsv_build_catalog", Path(__file__).with_name("build_catalog.py"))
bc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bc)


def artifact(name, digest):
    return {"name": name, "sha256": digest * 64, "size_bytes": 12}


def sources():
    return {
        "app": {**artifact("setup.exe", "A"), "version": "1.0.0"},
        "runtimes": {"nvidia": {"parts": [artifact("runtime.tar", "b")]},
                     "cpu": {"parts": [artifact("cpu.tar", "c")]}},
        "engine_core": {"packs": [artifact("base.zip", "d")]},
        "extras": {"extra": {"dest": "models", "files": [artifact("extra.pth", "e")]}},
        "gsv-cpp": {"engine": artifact("engine.zip", "f"), "shared": artifact("shared.zip", "1")},
        "roles": [{"id": "role", "pack": "role.zip", **artifact("role", "2"),
                   "pack_url": "https://modelscope.cn/models/Kara251/kara-gsv-model/resolve/commit/role.zip"}],
        "vcredist": artifact("vcredist-x64.zip", "3"),
    }


MIRRORS = {char * 64: f"https://modelscope.cn/models/Kara251/kara-gsv-model/resolve/commit/{char}"
           for char in "bcdef1"}


class CatalogMirrorTests(unittest.TestCase):
    def test_retired_cnb_assets_are_replaced_by_mapped_mirrors(self):
        rep = bc.Report()
        result = bc.build(sources(), rep, MIRRORS)
        self.assertEqual(rep.errors, [])
        paths = [
            ("runtimes", "nvidia", "parts", 0), ("runtimes", "cpu", "parts", 0),
            ("engine_core", "base"), ("extras", "extra", "files", 0),
            ("gsv-cpp", "engine"), ("gsv-cpp", "shared"),
        ]
        for path in paths:
            node = result
            for key in path:
                node = node[key]
            self.assertEqual(node["urls"], [MIRRORS[node["sha256"]]])
        self.assertEqual(result["vcredist"]["urls"], [bc.VCREDIST_URL])
        self.assertNotIn("/-/releases/", json.dumps({k: v for k, v in result.items() if k != "vcredist"}))
        target = "https://cdn.turingmirror.com/f/gpt-sovits-fabric/GPT-SoVITS-Fabric-Setup-1.0.0.exe"
        self.assertEqual(result["app"]["urls"], [target])
        self.assertEqual(result["app"]["gui"]["url"], target)
        self.assertEqual(result["manifest_urls"], [
            "https://www.turingmirror.com/releases/gpt-sovits-fabric/index.json",
            f"{bc.CNB_BASE}/-/git/raw/main/index.json",
            f"{bc.CNB_BASE}/-/git/raw/main/catalog/online_catalog.snippet.json",
        ])

    def test_an_asset_without_a_mirror_is_an_error(self):
        rep = bc.Report()
        bc.build(sources(), rep, {k: v for k, v in MIRRORS.items() if not k.startswith("b")})
        self.assertTrue(any(e.startswith("runtimes.nvidia") for e in rep.errors), rep.errors)

    def test_covers_use_the_raw_file(self):
        src = sources()
        src["roles"][0]["cover"] = "ch-banner/role.jpg"
        result = bc.build(src, bc.Report(), MIRRORS)
        self.assertEqual(result["roles"][0]["cover_url"], bc.raw_url("ch-banner/role.jpg"))

    def test_legacy_core_and_reapplying_mapping(self):
        src = sources()
        src["engine_core"] = artifact("legacy.zip", "d")
        mirrors = {**MIRRORS, "d" * 64: "https://modelscope.cn/models/Kara251/kara-gsv-model/resolve/commit/legacy.zip"}
        result = bc.build(src, bc.Report(), mirrors)
        bc.apply_modelscope(result, mirrors)
        self.assertEqual(result["engine_core"]["urls"], [mirrors["d" * 64]])

    def test_cli_needs_the_mapping_next_to_sources(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            source = root / "catalog" / "sources.json"
            source.parent.mkdir()
            source.write_text(json.dumps(sources()), encoding="utf-8")
            output = root / "index.json"
            bundled = root / "bundle.json"
            args = ["build_catalog.py", "--sources", str(source), "--out", str(output),
                    "--bundle", str(bundled)]
            with patch.object(sys, "argv", args), patch.object(bc, "loopback"):
                self.assertEqual(bc.main(), 1)  # no mapping: every large file is unavailable
            (source.parent / "modelscope.json").write_text(
                json.dumps({"repo": "Kara251/kara-gsv-model", "files": MIRRORS}), encoding="utf-8")
            with patch.object(sys, "argv", args), patch.object(bc, "loopback"):
                self.assertEqual(bc.main(), 0)
            result = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(result["runtimes"]["nvidia"]["parts"][0]["urls"], [MIRRORS["b" * 64]])
            bundle = json.loads(bundled.read_text(encoding="utf-8"))
            self.assertEqual(bundle["runtimes"], result["runtimes"])
            self.assertEqual(bundle["vcredist"], result["vcredist"])


if __name__ == "__main__":
    unittest.main()
