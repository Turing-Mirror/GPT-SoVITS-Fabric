"""Keep the authenticated loopback launcher when re-vendoring Gradio entrypoints."""
import ast
from pathlib import Path

ENTRYPOINTS = {
    "webui.py": "webui_port_main",
    "GPT_SoVITS/inference_webui.py": "infer_ttswebui",
    "GPT_SoVITS/inference_webui_fast.py": "infer_ttswebui",
    "tools/uvr5/webui.py": "webui_port_uvr5",
    "tools/subfix_webui.py": "int(args.webui_port_subfix)",
}


def secure_source(text: str, port: str) -> str:
    calls = [node for node in ast.walk(ast.parse(text)) if isinstance(node, ast.Call)
             and isinstance(node.func, ast.Attribute) and node.func.attr == "launch"]
    if not calls:
        if "launch_local(" not in text:
            raise ValueError("Gradio entrypoint has no recognized launcher")
        return text
    if len(calls) != 1 or ast.unparse(calls[0].func.value) not in ("app.queue()", "demo"):
        raise ValueError("Gradio launch contract changed; review the upstream entrypoint")
    call = calls[0]
    rows = text.splitlines(keepends=True)
    indent = " " * call.col_offset
    blocks = ast.unparse(call.func.value)
    replacement = (f"{indent}from tools.local_web_security import launch_local\n"
                   f"{indent}launch_local({blocks}, server_name=\"127.0.0.1\", server_port={port}, inbrowser=True)\n")
    rows[call.lineno - 1:call.end_lineno] = [replacement]
    return "".join(rows)


def check(root: Path) -> list[str]:
    problems = []
    if not (root / "tools/local_web_security.py").is_file():
        problems.append("missing legacy web security helper")
    for rel, port in ENTRYPOINTS.items():
        tree = ast.parse((root / rel).read_text(encoding="utf-8-sig"))
        calls = [n for n in ast.walk(tree) if isinstance(n, ast.Call)]
        secured = [n for n in calls if isinstance(n.func, ast.Name) and n.func.id == "launch_local"]
        if any(isinstance(n.func, ast.Attribute) and n.func.attr == "launch" for n in calls) or len(secured) != 1:
            problems.append(f"{rel}: missing exclusive secure launcher")
            continue
        args = {k.arg: ast.unparse(k.value) for k in secured[0].keywords}
        if args.get("server_name") != "'127.0.0.1'" or args.get("server_port") != port:
            problems.append(f"{rel}: invalid loopback launch configuration")
    return problems


def apply(root: Path) -> None:
    for rel, port in ENTRYPOINTS.items():
        path = root / rel
        raw = path.read_bytes()
        original = raw.decode("utf-8-sig").replace("\r\n", "\n")
        result = secure_source(original, port)
        if result != original:
            newline = "\r\n" if b"\r\n" in raw else "\n"
            path.write_bytes(result.replace("\n", newline).encode("utf-8"))
    problems = check(root)
    if problems:
        raise ValueError("; ".join(problems))
