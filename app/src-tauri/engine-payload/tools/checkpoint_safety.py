"""Restricted loading for every Fabric checkpoint, including imported models.

Audited model HParams and Lightning's saved pathlib values are restored as
inert data, never as the original executable or OS-specific classes.
No trusted/unrestricted fallback exists.
"""
from __future__ import annotations

import io
import os
import pickle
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


def load_checkpoint(file, *args, **kwargs):
    """Always use the restricted unpickler; old torch versions fail closed."""
    kwargs["weights_only"] = True
    try:
        with torch.serialization.safe_globals(SAFE_GLOBALS):
            return _plain(torch.load(file, *args, **kwargs))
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
