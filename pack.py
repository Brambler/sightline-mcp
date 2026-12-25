"""Packs the add-on for Sightline (Settings > Add-ons).

    cargo build --locked --release
    python -I pack.py <sightline-mcp.exe> <new file>.sightline-addon.zip

The zip holds addon.json, the program, LICENSE, and the licences of every
crate and of Rust's library in the program, read from cargo's and Rust's own
copies (no network). The same input gives the same zip.
"""

import json
import subprocess
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
LICENCE = ("licen", "copying", "notice", "unlicense")


def run(*args: str) -> str:
    return subprocess.run(args, cwd=HERE, check=True, capture_output=True, encoding="utf-8").stdout


def crates() -> list[dict]:
    """The crates built into the program, without this repository's own."""
    m = json.loads(run("cargo", "metadata", "--offline", "--locked", "--format-version", "1",
                       "--filter-platform", "x86_64-pc-windows-msvc"))
    nodes = {n["id"]: n for n in m["resolve"]["nodes"]}
    seen, todo = set(), [m["resolve"]["root"]]
    while todo:
        i = todo.pop()
        if i not in seen:
            seen.add(i)
            todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    found = [p for p in m["packages"] if p["id"] in seen and p["source"]]
    return sorted(found, key=lambda p: (p["name"], p["version"]))


def licences() -> str:
    """Each text once, under the names of the crates it came with."""
    by_text: dict[str, list[str]] = {}
    for p in crates():
        folder = Path(p["manifest_path"]).parent
        files = sorted(f for f in folder.iterdir() if f.is_file() and f.name.lower().startswith(LICENCE))
        if not files:
            sys.exit(f"{p['name']} has no licence file")
        for f in files:
            text = "\n".join(line.rstrip() for line in f.read_text("utf-8", "replace").strip().splitlines())
            by_text.setdefault(text, []).append(f"{p['name']} {p['version']} ({p['license']})")
    parts = ["Sightline Assistant contains the crates below, each under the licence that follows its name.\n"]
    parts += [f"{'=' * 78}\n{chr(10).join(names)}\n{'-' * 78}\n{text}\n" for text, names in by_text.items()]
    return "\n".join(parts)


def main() -> None:
    if len(sys.argv) != 3 or not sys.argv[2].endswith(".sightline-addon.zip"):
        sys.exit(__doc__)
    exe, out = Path(sys.argv[1]), Path(sys.argv[2])
    manifest = json.loads((HERE / "addon.json").read_text("utf-8"))
    cargo = run("cargo", "pkgid", "--offline").strip().replace("@", "#").rsplit("#", 1)[1]
    if cargo != manifest["version"]:
        sys.exit(f"addon.json says {manifest['version']}, Cargo.toml {cargo}")
    files = {
        "addon.json": (HERE / "addon.json").read_bytes(),
        manifest["program"]: exe.read_bytes(),
        "LICENSE": (HERE / "LICENSE").read_bytes(),
        "THIRD-PARTY.txt": licences().encode(),
        # Rust's own notices for its standard library.
        "RUST-LIBRARY.html": (Path(run("rustc", "--print", "sysroot").strip())
                              / "share/doc/rust/COPYRIGHT-library.html").read_bytes(),
    }
    # "x": never over a package that is there.
    with zipfile.ZipFile(out, "x", zipfile.ZIP_DEFLATED) as z:
        for name, data in files.items():
            z.writestr(zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0)), data, zipfile.ZIP_DEFLATED)
    print(f"{out} ({out.stat().st_size} bytes)")


main()
