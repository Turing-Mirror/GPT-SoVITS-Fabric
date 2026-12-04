"""Restricted loading for every Fabric checkpoint, including imported models.

Audited model HParams and Lightning's saved pathlib values are restored as
inert data, never as the original executable or OS-specific classes.
No trusted/unrestricted fallback exists.
"""
from __future__ import annotations

import io
import importlib
import os
import pickle
import tarfile
from pathlib import PurePosixPath, PureWindowsPath

import torch

# Covers library-owned deserialization too, including Lightning resume files.
# PyTorch gives this setting precedence over a library's weights_only=False.
os.environ["TORCH_FORCE_WEIGHTS_ONLY_LOAD"] = "1"


class UnsafeCheckpointError(ValueError):
    code = "unsafe_checkpoint"

    def __init__(self):
        super().__init__("checkpoint_unsafe: 此模型无法安全加载。请使用仅包含权重和配置数据的模型文件。")


class HParamsData:
    """No constructor, reducer, state hooks, imports or executable behavior."""


class PathData:
    """Only retain pickle's path components; no filesystem or path operations."""
    def __init__(self, *parts):
        self.parts = parts


class WindowsPathData(PathData):
    pass


class PosixPathData(PathData):
    pass


SAFE_GLOBALS = [
    (HParamsData, "utils.HParams"),
    (WindowsPathData, "pathlib.WindowsPath"),
    (WindowsPathData, "pathlib.PureWindowsPath"),
    (PosixPathData, "pathlib.PosixPath"),
    (PosixPathData, "pathlib.PurePosixPath"),
]


def _plain(value):
    if isinstance(value, PathData):
        if not isinstance(value.parts, tuple) or not all(type(part) is str for part in value.parts):
            raise UnsafeCheckpointError()
        pure = PureWindowsPath if isinstance(value, WindowsPathData) else PurePosixPath
        return str(pure(*value.parts))
    if isinstance(value, HParamsData):
        return {key: _plain(item) for key, item in vars(value).items()}
    if isinstance(value, dict):
        # Paths can occur as keys too. Retain OrderedDict and its metadata.
        items = [(_plain(key), _plain(item)) for key, item in value.items()]
        value.clear()
        value.update(items)
        return value
    if isinstance(value, list):
        return [_plain(item) for item in value]
    if isinstance(value, tuple):
        return tuple(_plain(item) for item in value)
    if isinstance(value, set):
        return {_plain(item) for item in value}
    return value


def _separation_globals():
    from tools.checkpoint_data import SEPARATION_GLOBALS
    return [(value if value is not None else getattr(importlib.import_module(module), name),
             f"{module}.{name}") for (module, name), value in SEPARATION_GLOBALS.items()]


def _restricted_separation(file, map_location):
    """Use RVC's exact-name unpickler without relaxing the global Torch policy.

    The public torch.load refuses custom pickle modules when FORCE_WEIGHTS_ONLY
    is set. Use its same ZIP/stream readers with the fixed restricted module;
    never unset the process-wide safeguard, dispatch TorchScript or accept TAR.
    This path also works on PyTorch 2.0, which has no safe_globals context.
    """
    from tools.checkpoint_data import separation_pickle
    serialization = torch.serialization
    policy = separation_pickle()
    with serialization._open_file_like(file, "rb") as source:
        if serialization._is_zipfile(source):
            with serialization._open_zipfile_reader(source) as archive:
                if serialization._is_torchscript_zip(archive):
                    raise pickle.UnpicklingError("TorchScript archives are not supported")
                return serialization._load(archive, map_location, policy, encoding="utf-8")
        position = source.tell()
        try:
            with tarfile.open(fileobj=source, mode="r:"):
                pass
        except tarfile.TarError:
            source.seek(position)
        else:
            raise pickle.UnpicklingError("legacy TAR checkpoints are not supported")
        return serialization._legacy_load(source, map_location, policy, encoding="utf-8")


def load_checkpoint(file, *args, checkpoint_kind=None, **kwargs):
    """Keep ordinary weights-only loading and fixed, inert separation metadata."""
    try:
        separation = checkpoint_kind == "separation"
        if separation and kwargs.get("weights_only") is False:
            raise UnsafeCheckpointError()
        kwargs["weights_only"] = True
        globals_ = SAFE_GLOBALS
        if separation:
            kwargs.pop("mmap", None)  # Match RVC; refused pickles must not retain mapped handles.
            if len(args) > 1 or "pickle_module" in kwargs:
                raise UnsafeCheckpointError()
            location = kwargs.get("map_location", args[0] if args else "cpu")
            if not callable(getattr(torch.serialization, "safe_globals", None)):
                return _plain(_restricted_separation(file, location))
            globals_ = SAFE_GLOBALS + _separation_globals()
        position = file.tell() if hasattr(file, "tell") else None
        with torch.serialization.safe_globals(globals_):
            try:
                state = torch.load(file, *args, **kwargs)
            except pickle.UnpicklingError:
                if not separation:
                    raise
                if position is not None:
                    file.seek(position)
                state = _restricted_separation(file, location)
            return _plain(state)
    except (pickle.UnpicklingError, TypeError, RuntimeError, AttributeError) as exc:
        raise UnsafeCheckpointError() from exc


def lightning_checkpoint_io():
    """Make Lightning's indirect resume load use the same data normalization."""
    from pytorch_lightning.plugins.io import TorchCheckpointIO

    class RestrictedCheckpointIO(TorchCheckpointIO):
        def load_checkpoint(self, path, map_location=None, weights_only=None):
            return load_checkpoint(path, map_location=map_location if map_location is not None else "cpu")

    return RestrictedCheckpointIO()


class SovitsCheckpointFile(io.BufferedReader):
    """Read the version-prefixed SoVITS ZIP without copying tensor data."""
    def read(self, size=-1):
        position = self.tell()
        data = super().read(size)
        if position < 2:
            count = min(2 - position, len(data))
            data = b"PK"[position:position + count] + data[count:]
        return data

    def readinto(self, buffer):
        data = self.read(len(buffer))
        buffer[:len(data)] = data
        return len(data)
