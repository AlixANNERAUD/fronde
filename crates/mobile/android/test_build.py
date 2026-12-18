"""No SDK, signing keys, Tauri CLI or network required."""

import json
import subprocess
import sys
import tempfile
import unittest
from hashlib import sha256
from pathlib import Path
from unittest.mock import call, patch
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import build


FIXTURE_CONFIG = {
    "version": "0.1.0",
    "bundle": {"android": {"versionCode": 1000, "autoIncrementVersionCode": False}},
}
RELEASE = ("package: name='fr.anneraud.fronde.mobile' versionCode='1000' versionName='0.1.0'\n"
           "sdkVersion:'26'\ntargetSdkVersion:'37'\nuses-permission: name='android.permission.INTERNET'\n")
DEBUG = RELEASE.replace("mobile'", "mobile.debug'") + "application-debuggable\n"
APPLICATION = '<application os:allowBackup="false" os:usesCleartextTraffic="false"/>'


def manifest_xml(application):
    return f'<manifest xmlns:os="http://schemas.android.com/apk/res/android">{application}</manifest>'


class Android(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.main = self.root / "app/src/main"
        self.activity = self.main / "java/fr/anneraud/fronde/mobile/MainActivity.kt"
        self.activity.parent.mkdir(parents=True)
        self.activity.write_text("package fr.anneraud.fronde.mobile\nclass MainActivity : TauriActivity() {}")
        self.manifest = self.main / "AndroidManifest.xml"
        self.manifest.write_text("""
            <manifest xmlns:android="http://schemas.android.com/apk/res/android">
              <uses-permission android:name="android.permission.INTERNET"/>
              <application android:usesCleartextTraffic="${usesCleartextTraffic}"/>
            </manifest>""")
        self.gradle = self.root / "app/build.gradle.kts"
        self.gradle.write_text('android {\n    compileSdk = 37\n    targetSdk = 37\n}\n')
        for folder in [self.root, self.root / "buildSrc"]:
            folder.mkdir(exist_ok=True)
            (folder / "build.gradle.kts").write_text('"com.android.tools.build:gradle:9.5.2"')
        self.props = self.root / "gradle/wrapper/gradle-wrapper.properties"
        self.props.parent.mkdir(parents=True)
        self.props.write_text(build.GRADLE_URL + "\n")
        self.props.with_suffix(".jar").write_bytes(b"fixture")
        wrapper = patch.object(build, "WRAPPER_SHA", sha256(b"fixture").hexdigest())
        wrapper.start()
        self.addCleanup(wrapper.stop)

    def test_prepare_twice(self):
        build.prepare(self.root)
        build.prepare(self.root)
        self.assertEqual(self.props.read_text().count("distributionSha256Sum=" + build.GRADLE_SHA), 1)
        self.assertEqual(self.gradle.read_text().count('ndkVersion = "29.0.14206865"'), 1)
        self.assertEqual(self.gradle.read_text().count('buildToolsVersion = "36.0.0"'), 1)
        self.assertEqual(self.gradle.read_text().count("compileSdk = 37"), 1)
        self.assertEqual(self.gradle.read_text().count("targetSdk = 37"), 1)
        manifest = ET.parse(self.manifest)
        self.assertEqual(manifest.find("application").get(build.ANDROID + "usesCleartextTraffic"), "false")
        self.assertEqual(manifest.find("application").get(build.ANDROID + "allowBackup"), "false")
        permissions = {entry.get(build.ANDROID + "name"): entry.get(build.TOOLS + "node")
                       for entry in manifest.findall("uses-permission")}
        self.assertEqual(permissions, {"android.permission.INTERNET": None,
                                       "android.permission.ACCESS_LOCAL_NETWORK": "remove"})
        self.assertIn("FLAG_SECURE", self.activity.read_text())
        self.assertIn("Apache License", (self.main / "assets/LICENSE").read_text())

    def test_reject_different_build_inputs(self):
        for path, data in [
            (self.props.with_suffix(".jar"), b"unexpected"),
            (self.props, b"distributionUrl=https://other.example/gradle.zip"),
            (self.props, (build.GRADLE_URL + "\ndistributionSha256Sum=wrong").encode()),
            (self.root / "buildSrc/build.gradle.kts", b"gradle:0"),
            (self.gradle, b"android { compileSdk = 35 }"),
            (self.gradle, self.gradle.read_bytes() + b'ndkVersion = "28"'),
            (self.gradle, self.gradle.read_bytes() + b'buildToolsVersion = "37.0.0"'),
            (self.gradle, self.gradle.read_bytes().replace(b"targetSdk = 37", b"targetSdk = 36")),
        ]:
            with self.subTest(path=path):
                original = path.read_bytes()
                path.write_bytes(data)
                with self.assertRaises(ValueError):
                    build.prepare(self.root)
                path.write_bytes(original)

    def test_install_uses_published_stable_sdk_paths(self):
        packages = subprocess.check_output(
            [sys.executable, build.MOBILE / "android/build.py", "sdk-packages"], text=True
        ).splitlines()
        self.assertEqual(packages, [
            "platforms;android-36",
            "platforms;android-37.0",
            "build-tools;36.0.0",
            "ndk;29.0.14206865",
        ])

    def test_sdk_preflight_rejects_missing_platform_and_preview_ndk(self):
        sdk = self.root / "sdk"
        ndk = sdk / "ndk" / "29.0.14206865"
        ndk.mkdir(parents=True)
        aapt = sdk / "build-tools" / "36.0.0" / "aapt"
        aapt.parent.mkdir(parents=True)
        aapt.touch()
        for platform in ("android-36", "android-37"):
            jar = sdk / "platforms" / platform / "android.jar"
            jar.parent.mkdir(parents=True)
            jar.touch()
        revision = ndk / "source.properties"
        revision.write_text("Pkg.Revision = 29.0.14206865\n")
        with self.assertRaisesRegex(ValueError, "platforms;android-37[.]0"):
            build.sdk_tools(sdk, ndk)
        jar = sdk / "platforms" / "android-37.0" / "android.jar"
        jar.parent.mkdir(parents=True)
        jar.touch()
        with self.assertRaisesRegex(ValueError, "apkanalyzer"):
            build.sdk_tools(sdk, ndk)
        analyzer = sdk / "cmdline-tools/19.0/bin/apkanalyzer"
        analyzer.parent.mkdir(parents=True)
        analyzer.touch()
        with self.assertRaisesRegex(ValueError, "apkanalyzer"):
            build.sdk_tools(sdk, ndk)
        analyzer.chmod(0o755)
        self.assertEqual(build.sdk_tools(sdk, ndk), (aapt, analyzer))
        latest = sdk / "cmdline-tools/latest/bin/apkanalyzer"
        latest.parent.mkdir(parents=True)
        latest.touch()
        latest.chmod(0o755)
        self.assertEqual(build.sdk_tools(sdk, ndk), (aapt, latest))
        revision.write_text("Pkg.Revision = 29.0.13846066-beta3\n")
        with self.assertRaisesRegex(ValueError, "ndk;29[.]0[.]14206865"):
            build.sdk_tools(sdk, ndk)

    def test_only_the_client_may_link_from_this_workspace(self):
        client = "fronde-mobile v0.1.0 (/src/crates/mobile)\ntauri v2.13.0\n"
        build.check_graph(client)
        for extra in ["fronde v0.1.0 (/src/crates/server)", "fronde-agent v0.1.0",
                      "agent-client-protocol v5.3.0", "new-name v0.1.0 (/src/crates/extra)"]:
            with self.assertRaises(ValueError):
                build.check_graph(client + extra)

    def test_workspace_version_is_not_pinned_to_the_first_build(self):
        manifest = self.root / "Cargo.toml"
        for version, code in [("0.1.0", 1000), ("0.1.1", 1001), ("0.2.0", 2000),
                              ("1.0.0", 1000000), ("2100.0.0", 2100000000)]:
            manifest.write_text(f'[workspace.package]\nversion = "{version}"\n')
            self.assertEqual(build.version_config(manifest), {
                "version": version,
                "bundle": {"android": {"versionCode": code, "autoIncrementVersionCode": False}},
            })

    def test_version_cannot_collide_or_overflow(self):
        manifest = self.root / "Cargo.toml"
        for version in [None, "0.0.0", "01.2.3", "1.2", "1.0.0-beta.1", "1.0.0+build",
                        "0.1000.0", "0.0.1000", "2100.0.1", "2101.0.0", "21000000000000000000.0.0"]:
            with self.subTest(version=version), self.assertRaises(ValueError):
                manifest.write_text("[workspace.package]\n" + (f'version = "{version}"\n' if version else ""))
                build.version_config(manifest)

    def test_stale_apk_version_is_rejected(self):
        for info in [
            "versionCode='2' versionName='0.1.0'",
            "versionCode='1000' versionName='1.0.0'",
            "versionCode='1000'",
            "versionName='0.1.0'",
        ]:
            badging = DEBUG.replace("versionCode='1000' versionName='0.1.0'", info)
            with self.subTest(info=info), self.assertRaisesRegex(ValueError, "package or version"):
                build.check_manifest(badging, debug=True, config=FIXTURE_CONFIG)

    def apk(self, config):
        apk = self.root / "fixture.apk"
        with ZipFile(apk, "w") as archive:
            archive.write(build.MOBILE / "LICENSE", "assets/LICENSE")
            archive.writestr("lib/arm64-v8a/libfronde_mobile.so", "fixture only")
            archive.writestr("assets/tauri.conf.json", json.dumps(config))
        return apk

    def test_packaged_tauri_config_must_match_workspace_version(self):
        build.check_apk_files(self.apk(FIXTURE_CONFIG), FIXTURE_CONFIG)
        for actual in [
            {**FIXTURE_CONFIG, "version": "0.1.1"},
            {**FIXTURE_CONFIG, "bundle": {"android": {"versionCode": 1001, "autoIncrementVersionCode": False}}},
            {**FIXTURE_CONFIG, "bundle": {"android": {"versionCode": 1000, "autoIncrementVersionCode": True}}},
        ]:
            with self.assertRaisesRegex(ValueError, "configuration disagrees"):
                build.check_apk_files(self.apk(actual), FIXTURE_CONFIG)

    def test_merged_permissions_and_package(self):
        info = ("package: name='fr.anneraud.fronde.mobile.debug' versionCode='1000' versionName='0.1.0'\n"
                "sdkVersion:'26'\ntargetSdkVersion:'37'\napplication-debuggable\n")
        internet = "uses-permission: name='android.permission.INTERNET'\n"
        receiver = "uses-permission: name='fr.anneraud.fronde.mobile.debug.DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION'\n"
        build.check_manifest(info + internet + receiver, debug=True, config=FIXTURE_CONFIG)
        for manifest in [info, info + internet + "uses-permission: name='android.permission.CAMERA'",
                         info + internet + "uses-permission-sdk-23: name='android.permission.ACCESS_LOCAL_NETWORK'",
                         info.replace(".debug", "") + internet,
                         info.replace("targetSdkVersion:'37'", "targetSdkVersion:'36'") + internet]:
            with self.assertRaises(ValueError):
                build.check_manifest(manifest, debug=True, config=FIXTURE_CONFIG)

    def test_variant_is_checked_independently_of_package_name(self):
        build.check_manifest(RELEASE, debug=False, config=FIXTURE_CONFIG)
        with self.assertRaisesRegex(ValueError, "debuggable"):
            build.check_manifest(RELEASE + "application-debuggable\n", debug=False, config=FIXTURE_CONFIG)
        with self.assertRaisesRegex(ValueError, "debuggable"):
            build.check_manifest(DEBUG.replace("application-debuggable", ""), debug=True, config=FIXTURE_CONFIG)

    def test_inspection_requires_one_matching_minimum_sdk_in_both_variants(self):
        apk = self.apk(FIXTURE_CONFIG)
        aapt = self.root / "sdk tools/aapt"
        for debug, manifest in [(True, DEBUG), (False, RELEASE)]:
            for minimum in [
                "", "sdkVersion:'25'\n", "sdkVersion:'27'\n", "sdkVersion:'26'\n" * 2,
                "sdkVersion:'26'\nsdkVersion:'27'\n", "sdkVersion:'26'\nsdkVersion:''\n",
            ]:
                badging = manifest.replace("sdkVersion:'26'\n", minimum)
                with (
                    self.subTest(debug=debug, minimum=minimum),
                    patch("subprocess.check_output", return_value=badging),
                    patch("subprocess.run"),
                    self.assertRaisesRegex(ValueError, "minimum.*26"),
                ):
                    build.inspect_apk(apk, aapt, self.root / "apkanalyzer", debug, FIXTURE_CONFIG)

    def test_both_final_apks_require_explicit_private_application_flags(self):
        apk = self.apk(FIXTURE_CONFIG)
        aapt = self.root / "sdk tools/aapt"
        for debug, badging in [(False, RELEASE), (True, DEBUG)]:
            for name in ("allowBackup", "usesCleartextTraffic"):
                attribute = f'os:{name}="false"'
                for replacement in ("", f'os:{name}="true"', f'{name}="false"', f'os:{name}="@bool/config"'):
                    xml = manifest_xml(APPLICATION.replace(attribute, replacement))
                    with (
                        self.subTest(debug=debug, name=name, replacement=replacement),
                        patch("subprocess.check_output", side_effect=[badging, xml]),
                        patch("subprocess.run") as signer,
                    ):
                        with self.assertRaisesRegex(ValueError, name):
                            build.inspect_apk(apk, aapt, self.root / "apkanalyzer", debug, FIXTURE_CONFIG)
                        signer.assert_not_called()

    def test_privacy_flags_must_belong_to_one_top_level_application(self):
        apk = self.apk(FIXTURE_CONFIG)
        for application in (
            "", APPLICATION * 2, f"<wrapper>{APPLICATION}</wrapper>",
            '<application><activity os:allowBackup="false" os:usesCleartextTraffic="false"/></application>',
        ):
            with (
                self.subTest(application=application),
                patch("subprocess.check_output", side_effect=[RELEASE, manifest_xml(application)]),
                self.assertRaisesRegex(ValueError, "application"),
            ):
                build.inspect_apk(apk, self.root / "aapt", self.root / "apkanalyzer", False, FIXTURE_CONFIG)

    def test_only_a_verified_debug_apk_can_be_staged(self):
        apk = self.apk(FIXTURE_CONFIG)
        aapt = self.root / "sdk tools/aapt"
        analyzer = self.root / "cli tools/apkanalyzer"
        xml = manifest_xml(APPLICATION).encode()
        with patch("subprocess.check_output", side_effect=[DEBUG, xml]) as dump, patch("subprocess.run") as run:
            build.inspect_apk(apk, aapt, analyzer, True, FIXTURE_CONFIG)
            self.assertEqual(dump.call_args_list, [
                call([aapt, "dump", "badging", apk], text=True), call([analyzer, "manifest", "print", apk]),
            ])
            run.assert_called_once_with([aapt.with_name("apksigner"), "verify", apk], check=True)
            dump.side_effect = [DEBUG, xml]
            run.side_effect = subprocess.CalledProcessError(1, "apksigner")
            with self.assertRaises(subprocess.CalledProcessError):
                build.inspect_apk(apk, aapt, analyzer, True, FIXTURE_CONFIG)
            dump.side_effect = [RELEASE, xml]
            run.reset_mock()
            build.inspect_apk(apk, aapt, analyzer, False, FIXTURE_CONFIG)
            run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
