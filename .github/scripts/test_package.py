"""Exercise the same archive entry point as the native runners, without a Rust build."""

import hashlib
import io
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile

from recover_packages import linux_binaries

SCRIPT = Path(__file__).with_name("package.py").resolve()
LINUX = "x86_64-unknown-linux-gnu"
WINDOWS = "x86_64-pc-windows-msvc"
DEB = "deb/Fronde_1.2.3_amd64.deb"
APPIMAGE = "appimage/Fronde_1.2.3_amd64.AppImage"
RPM = "rpm/Fronde-1.2.3-1.x86_64.rpm"


class Packages(unittest.TestCase):
    def setUp(self):
        self.new_fixture()

    def new_fixture(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.write("Cargo.toml", '[workspace.package]\nversion = "1.2.3"')
        for path in [
            "interface/dist/index.html",
            "interface/dist/assets/main.js.br",
            "components/dist/calendar.wasm",
            "components/dist/calendar.toml",
            "components/dist/echo.wasm",
            "python/python.wasm",
            "python/LICENSE",
            "python/LICENSE.tzdata",
            "python/lib/python3.15/os.py",
            "python/lib/python3.15/site-packages/tzdata/zoneinfo/UTC",
            "python/.installed",
            "fronde_token",
        ]:
            self.write(path)

    def write(self, name, data="fixture"):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(data, encoding="utf-8")
        return path

    def prepare_build(self, target, bundles):
        ext = ".exe" if target == WINDOWS else ""
        for program in ["fronde", "fronde-central"]:
            self.write(f"target/release/{program}{ext}", program).chmod(0o755)
        for bundle in bundles:
            self.write("target/release/bundle/" + bundle, bundle)

    def build(self, target, bundles):
        self.prepare_build(target, bundles)
        return self.package(target)

    def package(self, target):
        return subprocess.run(
            [sys.executable, SCRIPT, target], cwd=self.root, capture_output=True, text=True
        )

    def check_packages(self, target, bundles, extensions):
        result = self.build(target, bundles)
        self.assertEqual(result.returncode, 0, result.stderr)
        out = self.root / "target/packages"
        stem = f"v1.2.3-{target}"
        archive = ".zip" if target == WINDOWS else ".tar.gz"
        names = {f"fronde-{stem}{archive}", f"fronde-central-{stem}{archive}"}
        names.update(f"fronde-desktop-{stem}{ext}" for ext in extensions)
        sums = out / f"SHA256SUMS-{target}"
        self.assertEqual({p.name for p in out.iterdir()}, names | {sums.name})
        for bundle, extension in zip(bundles, extensions, strict=True):
            self.assertEqual((out / f"fronde-desktop-{stem}{extension}").read_bytes(), bundle.encode())
        self.assertEqual(
            sums.read_text().splitlines(),
            [f"{hashlib.sha256((out / name).read_bytes()).hexdigest()}  {name}" for name in sorted(names)],
        )
        for program in ["fronde", "fronde-central"]:
            folder = f"{program}-{stem}"
            file = out / (folder + archive)
            if target == WINDOWS:
                with zipfile.ZipFile(file) as package:
                    contents = set(package.namelist())
                binary = f"{folder}/{program}.exe"
            else:
                binary = f"{folder}/{program}"
                with tarfile.open(file) as package:
                    contents = set(package.getnames())
                    self.assertTrue(package.getmember(binary).mode & 0o111)
            expected = {binary}
            if program == "fronde":
                expected.update(f"{folder}/{p}" for p in [
                    "interface/dist/index.html",
                    "interface/dist/assets/main.js.br",
                    "components/calendar.wasm",
                    "components/calendar.toml",
                    "python/python.wasm",
                    "python/lib/python3.15/os.py",
                    "python/lib/python3.15/site-packages/tzdata/zoneinfo/UTC",
                    "python/LICENSE",
                    "python/LICENSE.tzdata",
                ])
            self.assertEqual(contents, expected)

    def test_linux(self):
        self.write("target/release/bundle/rpm/Fronde-1.2.2-1.x86_64.rpm", "stale")
        self.check_packages(LINUX, [DEB, APPIMAGE, RPM], [".deb", ".AppImage", ".rpm"])

    def linux_packages(self):
        result = self.build(LINUX, [DEB, APPIMAGE, RPM])
        self.assertEqual(result.returncode, 0, result.stderr)
        return self.root / "target/packages"

    def test_recovery_stages_only_the_two_packaged_executables(self):
        self.linux_packages()
        with linux_binaries(self.root / "target", "1.2.3") as directory:
            self.assertEqual(
                {p.name: p.read_bytes() for p in directory.iterdir()},
                {"fronde": b"fronde", "fronde-central": b"fronde-central"},
            )
            for program in directory.iterdir():
                self.assertEqual(program.stat().st_mode & 0o7777, 0o700)
        self.assertFalse(directory.exists())

    def reject_recovery(self, reason):
        with self.assertRaisesRegex(SystemExit, reason):
            with linux_binaries(self.root / "target", "1.2.3"):
                self.fail("unverified binaries reached recovery")

    def test_recovery_requires_one_matching_checksum_per_archive(self):
        out = self.linux_packages()
        sums = out / f"SHA256SUMS-{LINUX}"
        original = sums.read_text()
        for program in ["fronde", "fronde-central"]:
            name = f"{program}-v1.2.3-{LINUX}.tar.gz"
            line = next(row for row in original.splitlines(True) if row.endswith(f"  {name}\n"))
            for case, replacement in [
                ("missing", ""),
                ("duplicate", line * 2),
                ("incorrect", f"{'0' * 64}  {name}\n"),
            ]:
                with self.subTest(program=program, case=case):
                    sums.write_text(original.replace(line, replacement))
                    self.reject_recovery("checksum")

    def test_recovery_compares_bytes_with_the_native_build(self):
        self.linux_packages()
        binary = self.root / "target/release/fronde-central"
        binary.write_bytes(b"x" * binary.stat().st_size)
        self.reject_recovery("fronde-central")

    @unittest.skipIf(sys.platform == "win32", "creating symlinks may need privileges")
    def test_recovery_rejects_linked_inputs(self):
        out = self.linux_packages()
        for path in [
            out / f"SHA256SUMS-{LINUX}",
            out / f"fronde-v1.2.3-{LINUX}.tar.gz",
            self.root / "target/release/fronde-central",
            out,
            self.root / "target/release",
            self.root / "target",
        ]:
            with self.subTest(path=path):
                other = path.rename(self.root / "alternate")
                path.symlink_to(other, target_is_directory=other.is_dir())
                try:
                    self.reject_recovery("regular file")
                finally:
                    path.unlink()
                    other.rename(path)

    def test_recovery_rejects_ambiguous_or_unsafe_members_even_with_valid_hashes(self):
        out = self.linux_packages()
        folder = f"fronde-central-v1.2.3-{LINUX}"
        archive = out / f"{folder}.tar.gz"
        sums = out / f"SHA256SUMS-{LINUX}"
        others = [line for line in sums.read_text().splitlines(True) if archive.name not in line]
        for case in ["duplicate", "wrong path", "symlink", "hard link", "not executable", "empty"]:
            with self.subTest(case=case):
                member = tarfile.TarInfo(f"{folder}/fronde-central")
                member.mode = 0o644 if case == "not executable" else 0o755
                if case == "wrong path":
                    member.name = f"{folder}/../fronde-central"
                if case in ["symlink", "hard link"]:
                    member.type = tarfile.SYMTYPE if case == "symlink" else tarfile.LNKTYPE
                    member.linkname = "fronde"
                if member.isfile() and case != "empty":
                    member.size = len(b"fronde-central")
                with tarfile.open(archive, "w:gz") as package:
                    for _ in range(2 if case == "duplicate" else 1):
                        package.addfile(member, io.BytesIO(b"fronde-central"))
                digest = hashlib.sha256(archive.read_bytes()).hexdigest()
                sums.write_text("".join(others) + f"{digest}  {archive.name}\n")
                self.reject_recovery("fronde-central")

    def test_invalid_binary_fails_before_creating_packages(self):
        for target, ext, bundles in [
            (LINUX, "", [DEB, APPIMAGE, RPM]),
            (WINDOWS, ".exe", ["nsis/Fronde_1.2.3_x64-setup.exe"]),
        ]:
            for program in ["fronde", "fronde-central"]:
                binary = Path("target/release") / (program + ext)
                for case in ["missing", "empty", "directory"]:
                    with self.subTest(target=target, binary=binary, case=case):
                        self.new_fixture()
                        self.prepare_build(target, bundles)
                        path = self.root / binary
                        path.unlink()
                        if case == "empty":
                            path.touch()
                        elif case == "directory":
                            path.mkdir()

                        result = self.package(target)
                        self.assertEqual(result.returncode, 1)
                        self.assertEqual(result.stdout, "")
                        self.assertEqual(
                            result.stderr, f"expected non-empty regular binary at {binary}\n"
                        )
                        self.assertFalse((self.root / "target/packages").exists())

    @unittest.skipIf(sys.platform == "win32", "creating symlinks may need privileges")
    def test_binary_link_to_nonempty_file_is_still_accepted(self):
        self.prepare_build(LINUX, [DEB, APPIMAGE, RPM])
        binary = self.root / "target/release/fronde-central"
        other = binary.rename(self.root / "alternate")
        binary.symlink_to(other)
        result = self.package(LINUX)
        self.assertEqual(result.returncode, 0, result.stderr)
        folder = f"fronde-central-v1.2.3-{LINUX}"
        with tarfile.open(self.root / "target/packages" / f"{folder}.tar.gz") as package:
            self.assertIn(f"{folder}/fronde-central", package.getnames())

    def check_rejected_rpm(self):
        result = self.build(LINUX, [DEB, APPIMAGE])
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(str(Path(RPM)), result.stderr)
        self.assertFalse((self.root / "target/packages").exists())

    def test_missing_rpm(self):
        self.check_rejected_rpm()

    def test_empty_rpm(self):
        self.write("target/release/bundle/" + RPM, "")
        self.check_rejected_rpm()

    @unittest.skipIf(sys.platform == "win32", "creating symlinks may need privileges")
    def test_linked_rpm_or_directory(self):
        for link_directory in [False, True]:
            with self.subTest(link_directory=link_directory):
                self.new_fixture()
                other = self.write("alternate/" + RPM)
                expected = self.root / "target/release/bundle" / RPM
                if link_directory:
                    expected, other = expected.parent, other.parent
                expected.parent.mkdir(parents=True)
                expected.symlink_to(other, target_is_directory=link_directory)
                self.check_rejected_rpm()

    def test_windows(self):
        self.check_packages(WINDOWS, ["nsis/Fronde_1.2.3_x64-setup.exe"], ["-setup.exe"])

    def test_apple_silicon(self):
        self.check_packages("aarch64-apple-darwin", ["dmg/Fronde_1.2.3_aarch64.dmg"], [".dmg"])

    def test_intel_mac(self):
        self.check_packages("x86_64-apple-darwin", ["dmg/Fronde_1.2.3_x64.dmg"], [".dmg"])

    def test_missing_manifest(self):
        (self.root / "components/dist/calendar.toml").unlink()
        result = self.build(WINDOWS, ["nsis/Fronde_1.2.3_x64-setup.exe"])
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("calendar.toml", result.stderr)

    def test_missing_time_zones(self):
        (self.root / "python/lib/python3.15/site-packages/tzdata/zoneinfo/UTC").unlink()
        result = self.build(WINDOWS, ["nsis/Fronde_1.2.3_x64-setup.exe"])
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("tzdata", result.stderr)

    def test_mismatched_tauri_names(self):
        for target, bundle in [
            ("aarch64-apple-darwin", "dmg/OtherApp_1.2.3_aarch64.dmg"),
            ("aarch64-apple-darwin", "dmg/Fronde_1.2.3_x64.dmg"),
            ("x86_64-apple-darwin", "dmg/Fronde_1.2.3_aarch64.dmg"),
            (LINUX, "deb/Fronde_1.2.3_arm64.deb"),
            (LINUX, "appimage/Fronde_1.2.3_aarch64.AppImage"),
            (LINUX, "rpm/Fronde-1.2.3-1.aarch64.rpm"),
            (LINUX, "rpm/Fronde-1.2.3-1.amd64.rpm"),
            (LINUX, "rpm/Fronde-1.2.2-1.x86_64.rpm"),
            (LINUX, "rpm/Fronde-1.2.3-2.x86_64.rpm"),
            (LINUX, "rpm/Fronde-1.2.3.x86_64.rpm"),
            (LINUX, "rpm/fronde-1.2.3-1.x86_64.rpm"),
            (LINUX, "rpm/Fronde-1.2.3-1.x86_64.RPM"),
            (WINDOWS, "nsis/Fronde_1.2.3_arm64-setup.exe"),
            (WINDOWS, "nsis/fronde_1.2.3_x64-setup.exe"),
        ]:
            with self.subTest(target=target, bundle=bundle):
                self.new_fixture()
                bundles = [bundle]
                if target == LINUX:
                    bundles.extend(
                        b for b in [DEB, APPIMAGE, RPM] if Path(b).parent != Path(bundle).parent
                    )
                result = self.build(target, bundles)
                self.assertNotEqual(result.returncode, 0)
                directory = Path("target/release/bundle") / Path(bundle).parent
                self.assertIn(f"expected regular installer at {directory}", result.stderr)
                self.assertFalse((self.root / "target/packages").exists())

    @unittest.skipIf(sys.platform == "win32", "creating symlinks may need privileges")
    def test_linked_tauri_installer(self):
        other = self.write("not-an-installer")
        directory = self.root / "target/release/bundle/nsis"
        directory.mkdir(parents=True)
        (directory / "Fronde_1.2.3_x64-setup.exe").symlink_to(other)
        result = self.build(WINDOWS, [])
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("nsis", result.stderr)
        self.assertFalse((self.root / "target/packages").exists())

    @unittest.skipIf(sys.platform == "win32", "creating symlinks may need privileges")
    def test_linked_tauri_directory(self):
        other = self.write("alternate-build/Fronde_1.2.3_aarch64.dmg")
        directory = self.root / "target/release/bundle"
        directory.mkdir(parents=True)
        (directory / "dmg").symlink_to(other.parent, target_is_directory=True)
        result = self.build("aarch64-apple-darwin", [])
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("dmg", result.stderr)
        self.assertFalse((self.root / "target/packages").exists())

    def test_stale_installer(self):
        result = self.build(WINDOWS, ["nsis/Fronde_1.2.2_x64-setup.exe"])
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("nsis", result.stderr)


if __name__ == "__main__":
    unittest.main()
