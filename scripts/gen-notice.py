#!/usr/bin/env python3
"""Writes docs/THIRD_PARTY_RUST.md: every Rust crate Relay is built with (outside this repository), its version
and its licence, from `cargo metadata`. Run from the repository root:

    python3 scripts/gen-notice.py            # rewrites docs/THIRD_PARTY_RUST.md
    python3 scripts/gen-notice.py --check    # exits 1 when the file is out of date
    python3 scripts/gen-notice.py --licenses THIRD_PARTY.txt   # the licence texts the Windows packages ship

Only crates that end up in a build are listed (the dependency graph from the workspace members), not
crates that appear only in a lock file for other platforms.
"""
import json
import subprocess
import sys
from pathlib import Path

OUT = Path("docs/THIRD_PARTY_RUST.md")
HEADER = """# Third-party Rust crates

Relay is licensed MIT OR Apache-2.0 (see LICENSE-MIT and LICENSE-APACHE). It is built with the crates
below, each under the licence shown (an `OR` means the choice is Relay's, `AND` means all apply). Generated
by `scripts/gen-notice.py` from `cargo metadata`; do not edit by hand. The Android app's own libraries
(AndroidX, Compose, Kotlin and others) are Apache-2.0 and are listed in its dependency files.

| Crate | Version | Licence |
|---|---|---|
"""


def render() -> str:
    meta = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--format-version", "1", "--locked"], text=True, encoding="utf-8"
        )
    )
    members = set(meta["workspace_members"])
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    pkgs = {p["id"]: p for p in meta["packages"]}
    seen, stack = set(), list(members)
    while stack:
        i = stack.pop()
        if i in seen:
            continue
        seen.add(i)
        stack.extend(d["pkg"] for d in nodes[i]["deps"])
    rows = []
    for i in sorted(seen - members, key=lambda k: (pkgs[k]["name"], pkgs[k]["version"])):
        p = pkgs[i]
        lic = (p.get("license") or "see the crate").replace("|", "\\|")
        rows.append(f"| {p['name']} | {p['version']} | {lic} |")
    return HEADER + "\n".join(rows) + "\n"


# The crates the Windows exe and camera DLL are built from.
SHIPPED = ("pb-tray", "pb-camera-source")
NOTICE_NAMES = ("license", "licence", "copying", "copyright", "notice", "unlicense")


def notices(meta: dict) -> str:
    """The licence and notice files of every outside crate that SHIPPED links (dev-dependencies left out)."""
    members = set(meta["workspace_members"])
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    pkgs = {p["id"]: p for p in meta["packages"]}
    seen, stack = set(), [i for i in members if pkgs[i]["name"] in SHIPPED]
    while stack:
        i = stack.pop()
        if i not in seen:
            seen.add(i)
            stack.extend(
                d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] != "dev" for k in d["dep_kinds"])
            )
    if not seen - members:
        raise SystemExit("no third-party crates found: is the metadata right?")
    out = [
        "Third-party software in Relay for Windows.",
        "Each Rust crate below is listed with its declared licence and the licence files its package carries.",
    ]
    bare = []
    for i in sorted(seen - members, key=lambda k: (pkgs[k]["name"], pkgs[k]["version"])):
        p = pkgs[i]
        folder = Path(p["manifest_path"]).parent
        files = {f for f in folder.iterdir() if f.is_file() and f.name.lower().startswith(NOTICE_NAMES)}
        if p.get("license_file"):
            files.add(folder / p["license_file"])
        title = f"{p['name']} {p['version']} ({p.get('license') or 'see the licence file'})"
        if not files:
            authors = ", ".join(a.split(" <")[0] for a in p.get("authors") or [])
            bare.append(f"{title}{', by ' + authors if authors else ''}")
            continue
        out.append(f"{'=' * 78}\n{title}")
        for f in sorted(files):
            out.append(f"--- {f.name} ---\n{f.read_text(encoding='utf-8', errors='replace').strip()}")
    if bare:
        out.append(f"{'=' * 78}\nCrates whose package carries no licence file:\n" + "\n".join(bare))
        # Their standard texts, from Relay's own copies (the MIT one without Relay's copyright line).
        texts = Path(__file__).resolve().parents[1] / "License"
        mit = (texts / "LICENSE-MIT").read_text(encoding="utf-8")
        out.append(f"{'=' * 78}\nMIT License, for crates above that offer it\n\n{mit[mit.index('Permission is'):].strip()}")
        apache = (texts / "LICENSE-APACHE").read_text(encoding="utf-8")
        out.append(f"{'=' * 78}\nApache License 2.0, for crates above that offer it\n\n{apache.strip()}")
    return "\n\n".join(out) + "\n"


def main() -> int:
    if "--licenses" in sys.argv:
        target = Path(sys.argv[sys.argv.index("--licenses") + 1]).resolve()
        meta = json.loads(
            subprocess.check_output(
                ["cargo", "metadata", "--format-version", "1", "--locked",
                 "--filter-platform", "x86_64-pc-windows-msvc"],
                text=True, encoding="utf-8", cwd=Path(__file__).resolve().parents[1],
            )
        )
        target.write_text(notices(meta), encoding="utf-8")
        print(f"wrote {target}")
        return 0
    text = render()
    if "--check" in sys.argv:
        if not OUT.exists() or OUT.read_text(encoding="utf-8").replace("\r\n", "\n") != text:
            print(f"{OUT} is out of date: run python3 scripts/gen-notice.py")
            return 1
        print(f"{OUT} is up to date")
        return 0
    OUT.write_text(text, encoding="utf-8", newline="\n")
    print(f"wrote {OUT}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
