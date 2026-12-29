#!/usr/bin/env python3
"""Clean-room and security audit for the NectarPilot repository.

Checks:
1. No prohibited proprietary strings/domains appear in any repository text file
   (case-insensitive, skipping build outputs and vendored UI dependencies).
2. No opaque `.bin` model/dataset blobs exist outside build/dependency folders.
3. The UI (`ui/src/**`, `ui/index.html`, `ui/dashboard/**`) ships no external
   CDN URLs and no plain `http://` asset links inside `<script>`/`<link>` tags.

Prints a summary table and exits 0 when clean, or 1 with exact
`file:line: rule` diagnostics on any finding.
"""
from __future__ import annotations

import os
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
SELF = pathlib.Path(__file__).resolve()

SKIP_DIR_NAMES = {
    ".git",
    "target",
    "node_modules",
    ".pnpm-store",
    "__pycache__",
    ".venv",
    "venv",
}
SKIP_REL_DIRS = {
    "ui/dist",
}

# Proprietary vendor/product identifiers and domains that must never appear.
PROHIBITED_TOKENS = [
    "revolutionmacro",
    "nosyliam",
    "oreans",
    ".vlizer",
    "yoloobf",
    "beeswarm.live",
    "capturecontroller.dll",
    "streamencoder.dll",
    "winsparkle.dll",
    "revolutionmacrore",
]

# External CDN domains forbidden in the UI bundle.
CDN_DOMAINS = [
    "fonts.googleapis.com",
    "fonts.gstatic.com",
    "cdn.jsdelivr.net",
    "unpkg.com",
    "cdnjs.cloudflare.com",
]

HTTP_ASSET_LINK_RE = re.compile(
    r"<(?:script|link)\b[^>]*\b(?:src|href)\s*=\s*[\"']?http://",
    re.IGNORECASE,
)


def rel_posix(path: pathlib.Path) -> str:
    return path.relative_to(ROOT).as_posix()


def is_skipped_dir(path: pathlib.Path, name: str) -> bool:
    if name in SKIP_DIR_NAMES:
        return True
    try:
        rel = rel_posix(path)
    except ValueError:
        return True
    if rel in SKIP_REL_DIRS:
        return True
    return False


def collect_files() -> list[pathlib.Path]:
    files: list[pathlib.Path] = []
    for dirpath, dirnames, filenames in os.walk(ROOT):
        dir_path = pathlib.Path(dirpath)
        dirnames[:] = sorted(
            name for name in dirnames if not is_skipped_dir(dir_path / name, name)
        )
        for filename in sorted(filenames):
            path = dir_path / filename
            try:
                resolved = path.resolve()
            except OSError:
                resolved = path
            if resolved == SELF:
                continue
            files.append(path)
    return files


def read_text(path: pathlib.Path) -> str | None:
    try:
        data = path.read_bytes()
    except OSError:
        return None
    # Skip binary payloads (PNG/ONNX/etc.); only text files are scanned.
    if b"\x00" in data[:8192]:
        return None
    return data.decode("utf-8", errors="ignore")


def is_ui_file(rel: str) -> bool:
    return (
        rel.startswith("ui/src/")
        or rel == "ui/index.html"
        or rel.startswith("ui/dashboard/")
    )


def main() -> int:
    files = collect_files()
    violations: list[str] = []

    # Findings keyed by rule group for the summary table.
    counts = {
        "proprietary": 0,
        "bin": 0,
        "ui_cdn": 0,
        "ui_http": 0,
    }
    text_scanned = 0
    bin_scanned = 0
    ui_scanned = 0

    for path in files:
        rel = rel_posix(path)
        suffix = path.suffix.lower()

        # Rule group 2: opaque .bin artifacts anywhere outside skipped dirs.
        bin_scanned += 1
        if suffix == ".bin":
            counts["bin"] += 1
            violations.append(f"{rel}:1: opaque-bin-blob")

        text = read_text(path)
        if text is None:
            continue
        text_scanned += 1
        lowered_lines = text.splitlines()

        # Rule group 1: prohibited proprietary strings/domains.
        for lineno, line in enumerate(lowered_lines, start=1):
            lowered = line.lower()
            for token in PROHIBITED_TOKENS:
                if token in lowered:
                    counts["proprietary"] += 1
                    violations.append(f"{rel}:{lineno}: proprietary:{token}")

        # Rule group 3: UI external CDN URLs and plain http asset links.
        if is_ui_file(rel):
            ui_scanned += 1
            for lineno, line in enumerate(lowered_lines, start=1):
                lowered = line.lower()
                for domain in CDN_DOMAINS:
                    if domain in lowered:
                        counts["ui_cdn"] += 1
                        violations.append(f"{rel}:{lineno}: ui-cdn:{domain}")
                if HTTP_ASSET_LINK_RE.search(line):
                    counts["ui_http"] += 1
                    violations.append(f"{rel}:{lineno}: ui-http-asset-link")

    rows = [
        ("proprietary strings", f"{text_scanned} files", counts["proprietary"]),
        ("opaque .bin artifacts", f"{bin_scanned} files", counts["bin"]),
        ("external UI CDN / links", f"{ui_scanned} files", counts["ui_cdn"] + counts["ui_http"]),
    ]
    width_rule = max(len("rule"), *(len(row[0]) for row in rows))
    width_scan = max(len("scanned"), *(len(row[1]) for row in rows))
    width_find = max(len("findings"), 8)

    border = (
        "+-"
        + "-" * width_rule
        + "-+-"
        + "-" * width_scan
        + "-+-"
        + "-" * width_find
        + "-+"
    )

    def table_row(rule: str, scanned: str, findings) -> str:
        return (
            f"| {rule.ljust(width_rule)} | {scanned.ljust(width_scan)} | "
            f"{str(findings).ljust(width_find)} |"
        )

    print("NectarPilot clean-room & security audit")
    print(f"Repository: {ROOT}")
    print(border)
    print(table_row("rule", "scanned", "findings"))
    print(border)
    for rule, scanned, findings in rows:
        print(table_row(rule, scanned, findings))
    print(border)
    total = len(violations)
    print(f"TOTAL: {total} violation{'s' if total != 1 else ''}")

    if violations:
        print()
        print("Violations:")
        for line in violations:
            print(f"  {line}")
        return 1
    print("Clean-room audit passed with zero violations.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
