"""Apply/check the fail-closed loader policy when refreshing the pinned payload."""
from __future__ import annotations

import ast
from pathlib import Path

HELPER = "tools/checkpoint_safety.py"


def secure_source(text: str) -> str:
    tree = ast.parse(text)
    lines = text.splitlines(keepends=True)
    offsets = [0]
    for line in lines:
        offsets.append(offsets[-1] + len(line))

    def span(node):
        # AST columns are UTF-8 byte offsets, not character offsets.
        start = offsets[node.lineno - 1] + len(lines[node.lineno - 1].encode()[:node.col_offset].decode())
        end = offsets[node.end_lineno - 1] + len(lines[node.end_lineno - 1].encode()[:node.end_col_offset].decode())
        return start, end

    edits = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute) and ast.unparse(node.func) == "torch.load":
            edits.append((*span(node.func), "safe_torch_load"))
            for keyword in node.keywords:
                if keyword.arg == "weights_only":
                    edits.append((*span(keyword.value), "True"))
    aliases = {}
    for node in tree.body:
        if isinstance(node, ast.ImportFrom) and node.module == "tools.checkpoint_safety":
            if {alias.name for alias in node.names} == {"lightning_checkpoint_io"}:
                continue  # The dedicated Lightning patch owns this import.
            for alias in node.names:
                aliases[alias.name] = alias.asname
            start, end = span(node)
            if text[end:end + 1] == "\n": end += 1
            edits.append((start, end, ""))
    if not edits: return text
    aliases.setdefault("load_checkpoint", "safe_torch_load")
    for start, end, replacement in sorted(edits, reverse=True):
        text = text[:start] + replacement + text[end:]
    # Upstream scripts establish sys.path before importing tools. Keep that
    # bootstrap intact, but import the restricted loader before its first user.
    names = {alias or name for name, alias in aliases.items()}
    insert = None
    for node in ast.parse(text).body:
        if any(isinstance(child, ast.Name) and child.id in names for child in ast.walk(node)):
            decorators = getattr(node, "decorator_list", [])
            insert = min([node.lineno] + [d.lineno for d in decorators]) - 1
            break
    if insert is None: return text
    rows = text.splitlines(keepends=True)
    imported = ", ".join(name + (" as " + alias if alias else "") for name, alias in aliases.items())
    rows.insert(insert, "from tools.checkpoint_safety import " + imported + "\n")
    return "".join(rows)


def apply(root: Path) -> None:
    for path in root.rglob("*.py"):
        if path.relative_to(root).as_posix() == HELPER:
            continue
        raw = path.read_bytes()
        text = raw.decode("utf-8-sig").replace("\r\n", "\n")
        result = secure_source(text)
        if path.name == "s1_train.py":
            # Lightning delegates to torch internally. Do not allow its old
            # unrestricted resume default when refreshing upstream sources.
            result = result.replace('"weights_only" in inspect.signature(trainer.fit).parameters', 'True')
            result = result.replace('fit_kwargs["weights_only"] = False', 'fit_kwargs["weights_only"] = True')
            result = secure_lightning_resume(result)
        if result != text:
            newline = "\r\n" if b"\r\n" in raw else "\n"
            path.write_bytes(result.replace("\n", newline).encode("utf-8"))


def secure_lightning_resume(text: str) -> str:
    tree = ast.parse(text)
    trainers = [node for node in ast.walk(tree) if isinstance(node, ast.Call)
                and isinstance(node.func, ast.Name) and node.func.id == "Trainer"]
    if len(trainers) != 1:
        raise ValueError("Lightning Trainer contract changed; review the checkpoint IO plugin")
    trainer = trainers[0]
    plugins = next((keyword.value for keyword in trainer.keywords if keyword.arg == "plugins"), None)
    if plugins is None:
        rows = text.splitlines(keepends=True)
        index = trainer.lineno - 1
        patched = rows[index].replace("Trainer(", "Trainer(plugins=[lightning_checkpoint_io()],", 1)
        if patched == rows[index]:
            raise ValueError("Lightning Trainer formatting changed; review the checkpoint IO plugin")
        rows[index] = patched
        text = "".join(rows)
    elif ast.unparse(plugins) != "[lightning_checkpoint_io()]":
        raise ValueError("Lightning checkpoint IO plugin changed; review the Trainer contract")
    imports = [name.name for node in ast.parse(text).body if isinstance(node, ast.ImportFrom)
               and node.module == "tools.checkpoint_safety" for name in node.names]
    if "lightning_checkpoint_io" not in imports:
        main = next(node for node in ast.parse(text).body if isinstance(node, ast.FunctionDef) and node.name == "main")
        rows = text.splitlines(keepends=True)
        rows.insert(main.lineno - 1, "from tools.checkpoint_safety import lightning_checkpoint_io\n\n")
        text = "".join(rows)
    return text


def check(root: Path) -> list[str]:
    problems = []
    for path in root.rglob("*.py"):
        if path.relative_to(root).as_posix() == HELPER:
            continue
        tree = ast.parse(path.read_text(encoding="utf-8-sig"))
        if path.relative_to(root).as_posix() == "GPT_SoVITS/s1_train.py":
            trainers = [node for node in ast.walk(tree) if isinstance(node, ast.Call)
                        and isinstance(node.func, ast.Name) and node.func.id == "Trainer"]
            if len(trainers) != 1 or not any(keyword.arg == "plugins" and ast.unparse(keyword.value) == "[lightning_checkpoint_io()]" for keyword in trainers[0].keywords):
                problems.append(f"{path}: Lightning resume bypasses the restricted checkpoint IO")
        for node in ast.walk(tree):
            if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute) and ast.unparse(node.func) == "torch.load":
                problems.append(f"{path}:{node.lineno}: direct torch.load bypasses the restricted loader")
    return problems
