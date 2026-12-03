"""Restricted loading for every Fabric checkpoint, including imported models.

Only utils.HParams occurs outside PyTorch's built-in allowlist in the audited
official v1-v5 and local community checkpoints. It is restored as inert data,
never as the upstream Python class. No trusted/unrestricted fallback exists.
"""
from __future__ import annotations

import io
import os
import pickle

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


def _plain(value):
    if isinstance(value, HParamsData):
        return {key: _plain(item) for key, item in vars(value).items()}
    if isinstance(value, dict):
        for key in value:
            value[key] = _plain(value[key])
        return value
    if isinstance(value, list):
        return [_plain(item) for item in value]
    if isinstance(value, tuple):
        return tuple(_plain(item) for item in value)
    return value


def load_checkpoint(file, *args, **kwargs):
    """Always use the restricted unpickler; old torch versions fail closed."""
    kwargs["weights_only"] = True
    try:
        with torch.serialization.safe_globals([(HParamsData, "utils.HParams")]):
            return _plain(torch.load(file, *args, **kwargs))
    except (pickle.UnpicklingError, TypeError, RuntimeError, AttributeError) as exc:
        raise UnsafeCheckpointError() from exc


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
