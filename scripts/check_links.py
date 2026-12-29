#!/usr/bin/env python3
"""Check relative Markdown links in the repository.

Scans README.md, top-level markdown files, and docs/*.md. Ignores http(s),
mailto, and fragment-only links. Exits non-zero if a relative target is missing.
"""
from __future__ import annotations

import pathlib
import re
import sys

LINK_RE = re.compile(r"\[[^\]]*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")


def main() -> int:
    root = pathlib.Path(__file__).resolve().parent.parent
    files = [root / "README.md"]
    files += [p for p in root.glob("*.md") if p.name != "README.md"]
    files += sorted((root / "docs").glob("*.md"))
    files += sorted(
        p
        for p in (root / "ui").rglob("*.md")
        if "node_modules" not in p.parts and "dist" not in p.parts
    )

    broken: list[tuple[str, str]] = []
    checked = 0
    for path in files:
        if not path.exists():
            continue
        text = path.read_text(encoding="utf-8", errors="replace")
        for match in LINK_RE.finditer(text):
            target = match.group(1).strip()
            if target.startswith(("http://", "https://", "mailto:", "#")):
                continue
            rel = target.split("#", 1)[0]
            if not rel:
                continue
            checked += 1
            dest = (path.parent / rel).resolve()
            if not dest.exists():
                broken.append((str(path.relative_to(root)), target))

    print(f"checked {checked} relative links in {len(files)} markdown files")
    if broken:
        print(f"broken links: {len(broken)}")
        for source, target in broken:
            print(f"  {source}: {target}")
        return 1
    print("all relative links OK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
