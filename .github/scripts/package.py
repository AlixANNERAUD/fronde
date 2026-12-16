"""Package the host binaries and Tauri installers from one clean native build."""

import hashlib
from pathlib import Path
import re
import shutil
import sys
import tarfile
import tomllib
import zipfile


# Tauri CLI names the bundles after productName, the version and its own architecture suffix.
# Its suffixes differ from the Rust target triples we use in the public asset names.
BUNDLES = {
    "x86_64-unknown-linux-gnu": [
        ("deb", "amd64", ".deb"),
        ("appimage", "amd64", ".AppImage"),
        ("rpm", "x86_64", ".rpm"),
    ],
    "aarch64-apple-darwin": [("dmg", "aarch64", ".dmg")],
    "x86_64-apple-darwin": [("dmg", "x64", ".dmg")],
    "x86_64-pc-windows-msvc": [("nsis", "x64", "-setup.exe")],
}


def version():
    manifest = tomllib.loads(Path("Cargo.toml").read_text(encoding="utf-8"))
    value = manifest["workspace"]["package"]["version"]
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", value):
        raise SystemExit(f"expected a stable workspace version, got {value!r}")
    return value


def runtime():
    files = {
        Path("components/dist/calendar.wasm"): "components/calendar.wasm",
        Path("components/dist/calendar.toml"): "components/calendar.toml",
    }
    for directory in ["interface/dist", "python"]:
        for path in Path(directory).rglob("*"):
            if path.is_symlink():
                raise SystemExit(f"unexpected link in the runtime: {path}")
            if path.is_file() and not any(part.startswith(".") for part in path.parts):
                files[path] = path.as_posix()
    for path in [
        *files,
        Path("interface/dist/index.html"),
        Path("python/python.wasm"),
        Path("python/LICENSE"),
        Path("python/LICENSE.tzdata"),
    ]:
        if not path.is_file() or path.is_symlink():
            raise SystemExit(f"missing or invalid runtime file: {path}")
    for member in ["os.py", "site-packages/tzdata/zoneinfo/UTC"]:
        if not any(path.match(f"python/lib/python*/{member}") for path in files):
            raise SystemExit(f"missing Python runtime file: {member}")
    return files


def installers(release, target, number):
    found = {}
    for kind, arch, extension in BUNDLES[target]:
        directory = release / "bundle" / kind
        # Tauri uses RPM's name-version-release.arch convention, with release 1 by default.
        source = directory / (
            f"Fronde-{number}-1.{arch}{extension}" if kind == "rpm"
            else f"Fronde_{number}_{arch}{extension}"
        )
        if (
            not source.is_file()
            or any(path.is_symlink() for path in (source, *source.parents))
            or source.stat().st_size == 0
            or source.name not in {entry.name for entry in directory.iterdir()}
        ):
            raise SystemExit(f"expected regular installer at {source}")
        found[extension] = source
    return found


def assemble(target):
    release = Path("target/release")
    out = Path("target/packages")
    number = version()
    suffix = f"v{number}-{target}"
    windows = target.endswith("-msvc")
    resources = runtime()
    bundles = installers(release, target, number)
    binaries = {}
    for program in ["fronde", "fronde-central"]:
        binary = release / (program + (".exe" if windows else ""))
        if not binary.is_file() or binary.stat().st_size == 0:
            raise SystemExit(f"expected non-empty regular binary at {binary}")
        binaries[program] = binary

    out.mkdir()
    for program, binary in binaries.items():
        folder = f"{program}-{suffix}"
        files = {binary: binary.name}
        if program == "fronde":
            files.update(resources)
        if windows:
            with zipfile.ZipFile(out / f"{folder}.zip", "x", zipfile.ZIP_DEFLATED) as archive:
                for path, name in files.items():
                    archive.write(path, f"{folder}/{name}")
        else:
            with tarfile.open(out / f"{folder}.tar.gz", "x:gz") as archive:
                for path, name in files.items():
                    archive.add(path, f"{folder}/{name}", recursive=False)

    for extension, source in bundles.items():
        shutil.copyfile(source, out / f"fronde-desktop-{suffix}{extension}")

    # LF also on Windows: these lists are joined and checked on Linux before publication.
    with (out / f"SHA256SUMS-{target}").open("w", newline="\n") as sums:
        for path in sorted(out.iterdir(), key=lambda p: p.name):
            if path.name.startswith("fronde-"):
                with path.open("rb") as file:
                    digest = hashlib.file_digest(file, "sha256").hexdigest()
                print(f"{digest}  {path.name}", file=sums)


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in BUNDLES:
        raise SystemExit(f"usage: {sys.argv[0]} <native Rust target>")
    assemble(sys.argv[1])
