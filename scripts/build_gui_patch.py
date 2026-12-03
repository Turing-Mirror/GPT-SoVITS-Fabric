"""Build the frontend patch; signing is a separate release-environment step."""
import argparse
import hashlib
import json
from pathlib import Path
import zipfile

ROOT = Path(__file__).resolve().parents[1]


def build(frontend: Path, output: Path, version: str) -> None:
    if not (frontend / "index.html").is_file():
        raise ValueError("Build the frontend before packaging a GUI patch")
    output.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED) as archive:
        for path in sorted(frontend.rglob("*")):
            if path.is_file() and path.name not in {"tm_package.json", "tm_signed_release.json"}:
                archive.write(path, path.relative_to(frontend).as_posix())
        archive.writestr("tm_package.json", json.dumps({"version": version, "package_type": "gui_patch"}))
    output.with_suffix(output.suffix + ".sha256").write_text(hashlib.sha256(output.read_bytes()).hexdigest() + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--frontend", type=Path, default=ROOT / "app/frontend")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    version = json.loads((ROOT / "app/package.json").read_text(encoding="utf-8"))["version"]
    build(args.frontend, args.out or ROOT / f"dist/GPT-SoVITS-Fabric-GUI-{version}.zip", version)
