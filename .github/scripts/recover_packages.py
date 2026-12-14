"""Rehearse a cold restore with this job's two Linux CLI packages."""

from contextlib import contextmanager
import filecmp
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile

from package import version

LINUX = "x86_64-unknown-linux-gnu"


def regular_file(path):
    if any(p.is_symlink() for p in (path, *path.parents)) or not path.is_file():
        raise SystemExit(f"expected regular file at {path}")
    return path


def stage_cli(archive, digest, name, built, staged):
    with archive.open("rb") as raw:
        if hashlib.file_digest(raw, "sha256").hexdigest() != digest:
            raise SystemExit(f"missing or incorrect checksum for {archive}")
        raw.seek(0)
        # Keep reading to catch duplicates. Never extract paths or restore modes from tar.
        with tarfile.open(fileobj=raw, mode="r|gz") as package:
            for member in package:
                if member.name != name:
                    continue
                if (
                    staged.exists()
                    or member.type != tarfile.REGTYPE
                    or not member.mode & 0o100
                    or not member.size
                    or member.size != built.stat().st_size
                ):
                    raise SystemExit(f"invalid or duplicate executable in {archive}")
                with package.extractfile(member) as source, staged.open("xb") as dest:
                    shutil.copyfileobj(source, dest)
    if not staged.is_file() or not filecmp.cmp(staged, built, shallow=False):
        raise SystemExit(f"missing or mismatched executable in {archive}")
    staged.chmod(0o700)


@contextmanager
def linux_binaries(target, number):
    packages = target / "packages"
    manifest = regular_file(packages / f"SHA256SUMS-{LINUX}")
    checksums = {}
    for line in manifest.read_text(encoding="ascii").splitlines():
        match = re.fullmatch(r"([0-9a-f]{64})  ([A-Za-z0-9._-]+)", line)
        if not match or match[2] in checksums:
            raise SystemExit(f"invalid or duplicate checksum in {manifest}")
        checksums[match[2]] = match[1]

    # Keep executables on the build volume, outside the uploaded packages.
    with tempfile.TemporaryDirectory(dir=target, prefix="recovery-") as directory:
        binaries = Path(directory).resolve()
        for program in ("fronde", "fronde-central"):
            folder = f"{program}-v{number}-{LINUX}"
            archive = regular_file(packages / f"{folder}.tar.gz")
            built = regular_file(target / "release" / program)
            name = f"{folder}/{program}"
            stage_cli(archive, checksums.get(archive.name), name, built, binaries / program)
        yield binaries


if __name__ == "__main__":
    with linux_binaries(Path("target"), version()) as binaries:
        subprocess.run(
            [sys.executable, Path(__file__).with_name("test_recovery.py"), "-v"],
            env={**os.environ, "FRONDE_TEST_BIN_DIR": str(binaries)},
            check=True,
        )
