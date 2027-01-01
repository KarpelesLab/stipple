"""Compile standalone Rust guide examples using rustdoc in a downstream crate.

Use rust,no_run for complete examples (including hidden rustdoc lines),
plain rust for fragments that refer to names in the surrounding text.
The getting-started guide also includes partial functions and expressions
from the todo app. Check those against the example built and run in CI.
Run from any directory with Python 3.11+.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]


def examples(path):
    """Keep only no_run Rust fences, preserving line numbers for diagnostics."""
    lines = path.read_text(encoding="utf-8").splitlines()
    output = [""] * len(lines)
    count = 0
    start = None
    for i, line in enumerate(lines):
        if start is None:
            if re.fullmatch(r"```rust(?:,\s*|\s+)no_run\s*", line):
                start = i
        elif line.strip() == "```":
            output[start] = "```rust,no_run"
            output[start + 1:i + 1] = lines[start + 1:i + 1]
            start = None
            count += 1
    if start is not None:
        raise ValueError(f"{path}:{start + 1}: unclosed example")
    return count, "\n".join(output) + "\n"


def check_tutorial():
    """Keep the tutorial's excerpts in sync with the executable todo example."""
    path = ROOT / "docs/getting-started.md"
    source = (ROOT / "examples/todo/main.rs").read_text(encoding="utf-8")
    tutorial = path.read_text(encoding="utf-8")
    count = 0
    for match in re.finditer(r"^```rust(?:,\s*| +)ignore *\n(.*?)\n``` *$", tutorial, re.M | re.S):
        if match[1] not in source:
            line = tutorial.count("\n", 0, match.start()) + 1
            raise SystemExit(f"{path}:{line}: excerpt differs from examples/todo/main.rs")
        count += 1
    print(f"Checked {count} tutorial excerpts against examples/todo/main.rs", flush=True)


def main():
    check_tutorial()
    with tempfile.TemporaryDirectory(prefix="stipple-guides-") as tmp:
        app = Path(tmp)
        src = app / "src"
        src.mkdir()
        (app / "Cargo.toml").write_text(f"""
[package]
name = "stipple-guides"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies.stipple]
path = {json.dumps(str(ROOT), ensure_ascii=False)}
features = ["gpu", "audio", "video", "ass", "tokio"]
""", encoding="utf-8")
        modules = []
        total = 0
        for path in sorted((ROOT / "docs").rglob("*.md")):
            count, markdown = examples(path)
            if not count:
                continue
            total += count
            rel = path.relative_to(ROOT)
            dest = src / rel
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_text(markdown, encoding="utf-8")
            modules.append(f'#[doc = include_str!("{rel.as_posix()}")] pub mod guide_{len(modules)} {{}}')
        if not total:
            raise SystemExit("No standalone Rust guide examples found")
        print(f"Checking {total} guide examples from {len(modules)} files", flush=True)
        (src / "lib.rs").write_text("\n".join(modules), encoding="utf-8")
        env = os.environ.copy()
        env.setdefault("CARGO_TARGET_DIR", str(ROOT / "target"))
        subprocess.run(["cargo", "test", "--doc", "--manifest-path", str(app / "Cargo.toml")],
                       env=env, check=True)


if __name__ == "__main__":
    main()
