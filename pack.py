"""Builds the add-on and packs it for Sightline (Settings > Add-ons).

    python -I pack.py <new file>.sightline-addon.zip

The program is built here, because a plain `cargo build` isn't fit for others:
it holds this PC's folders, with the Windows user's name, and it needs
VCRUNTIME140.dll, which a clean Windows doesn't have. Nothing is packed that
still has either, or this PC's or its user's name.

It is always built anew, in a folder of its own that is removed afterwards,
and without the compiler settings of this PC's environment, so nothing of an
earlier build gets in.

The zip holds addon.json, the program, LICENSE, and the licences of every
crate and of Rust's library in the program, read from cargo's and Rust's own
copies (no network). The same source, path and toolchain give the same zip.
"""

import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
LICENCE = ("licen", "copying", "notice", "unlicense")
TARGET = "x86_64-pc-windows-msvc"
# What no package may hold, whoever builds it.
PRIVATE = {
    "a user's folder": rb"(?i)[a-z]:[\\/]+users[\\/]+|/(c/users|home)/[a-z0-9_.-]+/",
    "a folder on a drive": rb"(?i)(?<![a-z0-9])[a-z]:[\\/]+[a-z0-9_.$ -]{2,}[\\/]",
    "a SteamID": rb"7656119\d{10}",
    "a Microsoft runtime that Windows doesn't bring": rb"(?i)(vcruntime|msvcp)\d+\w*\.dll",
}


# What a PC's environment may change in a build, also for the C in `ring`. An
# empty wrapper also puts aside one from cargo's own settings.
ENV = {k: v for k, v in os.environ.items()
       if not re.match(r"(?i)(RUSTC|RUSTDOC|RUSTFLAGS|CARGO_ENCODED_\w+|CARGO_PROFILE_\w+|CARGO_TARGET_(?!DIR$)\w+"
                       r"|CARGO_BUILD_(?!JOBS$|TARGET_DIR$)\w+|RUSTC_\w+|_?(CL|LINK)_?|CRATE_CC_\w+|RING_\w+"
                       r"|((HOST|TARGET)_)?(CC|CXX|AR|RANLIB|CFLAGS|CXXFLAGS|CPPFLAGS|ARFLAGS)(_.*)?)$", k)
       } | {"RUSTC_WRAPPER": "", "RUSTC_WORKSPACE_WRAPPER": ""}


def run(*args: str) -> str:
    return subprocess.run(args, cwd=HERE, env=ENV, check=True, capture_output=True, encoding="utf-8").stdout


def crates() -> list[dict]:
    """The crates built into the program, without this repository's own."""
    m = json.loads(run("cargo", "metadata", "--offline", "--locked", "--format-version", "1",
                       "--filter-platform", TARGET))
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


def repository() -> Path:
    """This folder, or Sightline's own repository, where the shared crate lies outside."""
    return HERE.parents[1] if "../../crates/" in (HERE / "Cargo.toml").read_text("utf-8") else HERE


def folders() -> dict[str, str]:
    """This PC's folders that rustc writes into a program, and what it writes instead."""
    home = Path.home()
    here = json.loads(run("cargo", "metadata", "--offline", "--locked", "--no-deps", "--format-version", "1"))
    found = {
        os.environ.get("CARGO_HOME") or str(home / ".cargo"): "cargo",
        run("rustc", "--print", "sysroot").strip(): "rust",
        here["workspace_root"]: "sightline-assistant",
        here["target_directory"]: "target",
    }
    if repository() != HERE:
        found[str(repository())] = "sightline"
    return found


def build() -> bytes:
    """The program, with Microsoft's runtime inside and without this PC's folders."""
    # `/Brepro`: the linker writes no time into the program.
    flags = ["-C", "target-feature=+crt-static", "-C", "link-arg=/Brepro"]
    found = folders()
    # rustc goes by the last one that fits, so the longest comes last.
    for folder, name in sorted(found.items(), key=lambda f: len(f[0])):
        flags.append(f"--remap-path-prefix={folder}={name}")
    # Always the same name: it goes into the program's hashes.
    made_in = Path(next(f for f, name in found.items() if name == "target")) / "pack"
    made_in.parent.mkdir(parents=True, exist_ok=True)
    try:
        made_in.mkdir()
    except FileExistsError:
        sys.exit(f"{made_in} is there: another run is packing, or one was cut off. If none is, delete it.")
    try:
        made = subprocess.run(["cargo", "build", "--locked", "--release", "--target", TARGET,
                               "--target-dir", str(made_in), "--message-format", "json-render-diagnostics"],
                              cwd=HERE, env=ENV | {"CARGO_ENCODED_RUSTFLAGS": "\x1f".join(flags)},
                              check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout
        exes = [m["executable"] for m in map(json.loads, made.splitlines()) if m.get("executable")]
        if len(exes) != 1:
            sys.exit(f"expected one program, cargo made {exes}")
        return Path(exes[0]).read_bytes()
    finally:
        shutil.rmtree(made_in)


def settings() -> list[Path]:
    """Cargo's own settings files that hold for this build."""
    home = Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo")
    places = {home, *(p / ".cargo" for p in (HERE, *HERE.parents))}
    return sorted(p / n for p in places for n in ("config", "config.toml") if (p / n).is_file())


def source() -> str:
    """The commit this was built from, if this is a Git checkout."""
    try:
        # Not that of a repository this folder happens to lie in.
        if Path(run("git", "rev-parse", "--show-toplevel").strip()).resolve() != repository():
            return "no Git checkout"
        commit = run("git", "rev-parse", "HEAD").strip()
        return commit + (" with changes that aren't committed" if run("git", "status", "--porcelain").strip() else "")
    except (OSError, subprocess.CalledProcessError):
        return "no Git checkout"


def check(name: str, data: bytes) -> None:
    """Stops if a file holds something that isn't for others, also as UTF-16."""
    looks = dict(PRIVATE)
    for folder in {str(Path.home()), *folders()}:
        for f in (folder, folder.replace("\\", "/")):
            looks[f"the folder {f}"] = b"(?i)" + re.escape(f.encode())
            looks[f"the folder {f} as UTF-16"] = b"(?i)" + re.escape(f.encode("utf-16-le"))
    for what, own in (("user", os.environ.get("USERNAME")), ("PC", os.environ.get("COMPUTERNAME"))):
        if own:
            looks[f"this {what}'s name"] = b"(?i)(?<![a-z0-9])" + re.escape(own.encode()) + b"(?![a-z0-9])"
            looks[f"this {what}'s name as UTF-16"] = (b"(?i)(?<![a-z0-9]\0)" + re.escape(own.encode("utf-16-le"))
                                                     + b"(?![a-z0-9]\0)")
    # What is written in UTF-16, one text a line. Taking every second byte of
    # everything would find drives in the program's code.
    wide = b"\n".join(run[::2] for run in re.findall(rb"(?:[\x20-\x7e]\0){4,}", data))
    for text in (data, wide):
        for what, look in looks.items():
            if found := re.search(look, text):
                near = text[max(0, found.start() - 20):found.end() + 60]
                sys.exit(f"{name} holds {what}: {near!r}")


def main() -> None:
    if os.name != "nt" or len(sys.argv) != 2 or not sys.argv[1].endswith(".sightline-addon.zip"):
        sys.exit(__doc__)
    out = Path(sys.argv[1]).absolute()
    if out.exists():
        sys.exit(f"{out} is there already")
    manifest = json.loads((HERE / "addon.json").read_text("utf-8"))
    cargo = run("cargo", "pkgid", "--offline").strip().replace("@", "#").rsplit("#", 1)[1]
    if cargo != manifest["version"]:
        sys.exit(f"addon.json says {manifest['version']}, Cargo.toml {cargo}")
    commit = source()
    files = {
        "addon.json": (HERE / "addon.json").read_bytes(),
        manifest["program"]: build(),
        "LICENSE": (HERE / "LICENSE").read_bytes(),
        "THIRD-PARTY.txt": licences().encode(),
        # Rust's own notices for its standard library.
        "RUST-LIBRARY.html": (Path(run("rustc", "--print", "sysroot").strip())
                              / "share/doc/rust/COPYRIGHT-library.html").read_bytes(),
    }
    for name, data in files.items():
        check(name, data)
    # Made whole in memory. Cut off while it is written, it lacks its index and
    # doesn't open.
    whole = io.BytesIO()
    with zipfile.ZipFile(whole, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in files.items():
            z.writestr(zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0)), data, zipfile.ZIP_DEFLATED)
    # "x": never over a package that is there.
    with open(out, "xb") as f:
        f.write(whole.getvalue())
    print(f"{out} ({out.stat().st_size} bytes, SHA-256 {hashlib.sha256(out.read_bytes()).hexdigest()})")
    print(f"{manifest['program']}: SHA-256 {hashlib.sha256(files[manifest['program']]).hexdigest()}")
    print(f"Built from: {commit}")
    print(run("rustc", "--version").strip())
    for f in settings():
        print(f"Cargo's settings in {f} count too: look whether they change the program.")


main()
