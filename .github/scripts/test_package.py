"""Exercise the same archive entry point as the native runners, without a Rust build."""

import hashlib
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile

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

    def build(self, target, bundles):
        ext = ".exe" if target == WINDOWS else ""
        for program in ["fronde", "fronde-central"]:
            self.write(f"target/release/{program}{ext}").chmod(0o755)
        for bundle in bundles:
            self.write("target/release/bundle/" + bundle, bundle)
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
