"""Generate and check a Tauri Android project. Never publish or supply signing keys."""

import argparse
import json
import os
import re
import shutil
import subprocess
import tomllib
from hashlib import sha256
from pathlib import Path
from xml.etree import ElementTree as ET
from zipfile import ZipFile

MOBILE = Path(__file__).resolve().parents[1]
WORKSPACE = MOBILE.parents[1] / "Cargo.toml"
PACKAGE = "fr.anneraud.fronde.mobile"
# Google publishes API 37 as android-37.0, unlike earlier base platform IDs.
TARGET_SDK = 37
PLATFORMS = ("android-36", f"android-{TARGET_SDK}.0")
BUILD_TOOLS = "36.0.0"  # The minimum and default for AGP 9.5.
NDK = "29.0.14206865"  # r29 final, not the CLI's r29 beta 3 fallback.
SDK_PACKAGES = tuple(f"platforms;{sdk}" for sdk in PLATFORMS) + (
    f"build-tools;{BUILD_TOOLS}", f"ndk;{NDK}",
)
GRADLE_URL = r"distributionUrl=https\://services.gradle.org/distributions/gradle-9.9.2-bin.zip"
GRADLE_SHA = "971fcd7150ca4ba04852c0b2ca0d2d0ab9468e14b03473eab19528809914c76b"
WRAPPER_SHA = "497c8c2a7e5031f6aa847f88104aa80a93532ec32ee17bdb8d1d2f67a194a9c7"
ANDROID = "{http://schemas.android.com/apk/res/android}"
TOOLS = "{http://schemas.android.com/tools}"


def gradle_declarations(gradle, field):
    return re.findall(rf"^[ \t]*({field}\b[^\r\n]*)", gradle, re.M)


def prepare(root):
    """Apply the Android-only changes before Gradle runs. gen/ is disposable."""
    props = root / "gradle/wrapper/gradle-wrapper.properties"
    lines = props.read_text().splitlines()
    checksum = "distributionSha256Sum=" + GRADLE_SHA
    if (sha256(props.with_suffix(".jar").read_bytes()).hexdigest() != WRAPPER_SHA
            or [s for s in lines if s.startswith("distributionUrl")] != [GRADLE_URL]
            or [s for s in lines if s.startswith("distributionSha256Sum")] not in ([], [checksum])):
        raise ValueError("Unexpected Gradle wrapper. Regenerate with Tauri CLI 2.13.0.")
    for folder in (root, root / "buildSrc"):
        if '"com.android.tools.build:gradle:9.5.2"' not in (folder / "build.gradle.kts").read_text():
            raise ValueError("Expected Android Gradle plugin 9.5.2")
    app = root / "app/build.gradle.kts"
    gradle = app.read_text()
    if gradle.count("android {") != 1:
        raise ValueError("Unexpected Android build template")
    for key in ("compileSdk", "targetSdk"):
        if gradle_declarations(gradle, key) != [f"{key} = {TARGET_SDK}"]:
            raise ValueError(f"Expected Tauri template with {key} = {TARGET_SDK}")
    pins = []
    for key, version in (("ndkVersion", NDK), ("buildToolsVersion", BUILD_TOOLS)):
        target = f'{key} = "{version}"'
        present = gradle_declarations(gradle, key)
        if not present:
            pins.append(target)
        elif present != [target]:
            raise ValueError(f"Regenerate gen/android: expected {target}")
    if checksum not in lines:
        props.write_text("\n".join([*lines, checksum, ""]))
    if pins:
        app.write_text(gradle.replace("android {", "android {" + "".join(f"\n    {pin}" for pin in pins)))

    main = root / "app/src/main"
    manifest = main / "AndroidManifest.xml"
    ET.register_namespace("android", ANDROID[1:-1])
    ET.register_namespace("tools", TOOLS[1:-1])
    tree = ET.parse(manifest)
    application = tree.find("application")
    application.set(ANDROID + "usesCleartextTraffic", "false")
    application.set(ANDROID + "allowBackup", "false")
    # Tauri declares LAN access in its debug manifest for the dev server. We have none.
    permission = "android.permission.ACCESS_LOCAL_NETWORK"
    if not any(p.get(ANDROID + "name") == permission for p in tree.findall("uses-permission")):
        tree.getroot().insert(0, ET.Element("uses-permission", {
            ANDROID + "name": permission, TOOLS + "node": "remove"
        }))
    ET.indent(tree)
    tree.write(manifest, encoding="utf-8", xml_declaration=True)

    activity = main / "java" / PACKAGE.replace(".", "/") / "MainActivity.kt"
    if not activity.is_file():
        raise ValueError("Unexpected generated Android package")
    shutil.copyfile(MOBILE / "android/MainActivity.kt", activity)
    (main / "assets").mkdir(exist_ok=True)
    shutil.copyfile(MOBILE / "LICENSE", main / "assets/LICENSE")


def check_graph(tree):
    """The workspace lockfile also describes the server. Check the actual app graph."""
    for line in tree.strip().splitlines():
        name = line.split()[0]
        if name != "fronde-mobile" and (name in {"fronde", "agent-client-protocol"}
                                       or name.startswith("fronde-") or " (/" in line):
            raise ValueError(f"Unexpected client dependency: {name}")


def version_config(manifest):
    """Use one durable, collision-free version for clean source builds."""
    with manifest.open("rb") as source:
        workspace = tomllib.load(source)
    try:
        version = workspace["workspace"]["package"]["version"]
    except (KeyError, TypeError) as error:
        raise ValueError("Set the workspace package version in Cargo.toml") from error
    stable = r"(0|[1-9][0-9]{0,3})\.(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})"
    match = re.fullmatch(stable, version) if isinstance(version, str) else None
    if not match:
        raise ValueError("Mobile builds require a stable X.Y.Z workspace version; Y and Z must be 0..999")
    major, minor, patch = (int(part) for part in match.groups())
    code = major * 1_000_000 + minor * 1_000 + patch
    if not 1 <= code <= 2_100_000_000:
        raise ValueError(f"Android versionCode outside 1..2100000000: {code}")
    return {"version": version, "bundle": {"android": {
        "versionCode": code, "autoIncrementVersionCode": False,
    }}}


def check_manifest(badging, debug, config):
    package = PACKAGE + (".debug" if debug else "")
    packages = re.findall(r"^package: (.*)$", badging, re.M)
    fields = re.findall(r"\b(name|versionName|versionCode)='([^']*)'", packages[0]) if len(packages) == 1 else []
    expected = {"name": package, "versionName": config["version"],
                "versionCode": str(config["bundle"]["android"]["versionCode"])}
    if len(fields) != len(expected) or dict(fields) != expected:
        raise ValueError(f"Unexpected APK package or version, expected {expected}")
    if ("application-debuggable" in badging.splitlines()) != debug:
        raise ValueError(f"Expected APK debuggable={debug}")
    minimum = json.loads((MOBILE / "tauri.conf.json").read_text())["bundle"]["android"]["minSdkVersion"]
    sdk_lines = [line for line in badging.splitlines() if line.startswith("sdkVersion:")]
    if sdk_lines != [f"sdkVersion:'{minimum}'"]:
        raise ValueError(f"Expected APK minimum Android API {minimum} from tauri.conf.json")
    if re.findall(r"^targetSdkVersion:'([^']+)'$", badging, re.M) != [str(TARGET_SDK)]:
        raise ValueError(f"APK must target Android API {TARGET_SDK}")
    permissions = set(re.findall(r"^uses-permission[^:]*: name='([^']+)'", badging, re.M))
    permissions.discard(package + ".DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION")
    if permissions != {"android.permission.INTERNET"}:
        raise ValueError(f"Review APK permissions: {sorted(permissions)}")


def check_apk_files(apk, config):
    with ZipFile(apk) as archive:
        actual = json.loads(archive.read("assets/tauri.conf.json"))
        android = actual["bundle"]["android"]
        if actual["version"] != config["version"] or any(
            android.get(key) != value for key, value in config["bundle"]["android"].items()
        ):
            raise ValueError("APK Tauri configuration disagrees with workspace version")
        if "lib/arm64-v8a/libfronde_mobile.so" not in archive.namelist():
            raise ValueError("Missing arm64 client library")
        if archive.read("assets/LICENSE") != (MOBILE / "LICENSE").read_bytes():
            raise ValueError("Missing Android license")


def check_application_flags(xml):
    manifest = ET.fromstring(xml)
    applications = manifest.findall("application")
    if manifest.tag != "manifest" or len(applications) != 1:
        raise ValueError("Expected one application in the packaged Android manifest")
    for flag in ("allowBackup", "usesCleartextTraffic"):
        if applications[0].get(ANDROID + flag) != "false":
            raise ValueError(f'Expected APK application android:{flag}="false"')


def inspect_apk(apk, aapt, analyzer, debug, config):
    badging = subprocess.check_output([aapt, "dump", "badging", apk], text=True)
    check_manifest(badging, debug, config)
    check_application_flags(subprocess.check_output([analyzer, "manifest", "print", apk]))
    check_apk_files(apk, config)
    if debug:
        subprocess.run([aapt.with_name("apksigner"), "verify", apk], check=True)


def sdk_tools(sdk, ndk):
    """Fail before Tauri can choose its automatic SDK or NDK fallback."""
    aapt = sdk / "build-tools" / BUILD_TOOLS / "aapt"
    for platform in PLATFORMS:
        if not (sdk / "platforms" / platform / "android.jar").is_file():
            raise ValueError(f"Install platforms;{platform} into ANDROID_HOME")
    if not aapt.is_file():
        raise ValueError(f"Install build-tools;{BUILD_TOOLS} into ANDROID_HOME")
    source = ndk / "source.properties"
    if not source.is_file() or re.findall(
        r"^Pkg\.Revision[ \t]*=[ \t]*(\S+)[ \t]*$", source.read_text(), re.M
    ) != [NDK]:
        raise ValueError(f"Install ndk;{NDK} and check NDK_HOME")
    cli = sdk / "cmdline-tools"
    installed = [p for p in cli.glob("*/bin/apkanalyzer") if p.is_file() and os.access(p, os.X_OK)]
    latest = cli / "latest/bin/apkanalyzer"
    if latest in installed:
        return aapt, latest
    if len(installed) == 1:
        return aapt, installed[0]
    raise ValueError("Install an executable apkanalyzer in ANDROID_HOME/cmdline-tools/latest/bin")


def build(debug):
    config = version_config(WORKSPACE)
    overlay = ["--config", json.dumps(config)]
    os.chdir(MOBILE)
    sdk = Path(os.environ["ANDROID_HOME"])
    ndk = Path(os.environ.get("NDK_HOME", sdk / "ndk" / NDK))
    aapt, analyzer = sdk_tools(sdk, ndk)
    os.environ["NDK_HOME"] = str(ndk.resolve())
    tauri = ["cargo", "tauri"]
    if subprocess.check_output([*tauri, "--version"], text=True).split()[-1] != "2.13.0":
        raise ValueError("Install Tauri CLI 2.13.0")
    check_graph(subprocess.check_output([
        "cargo", "tree", "--locked", "-p", "fronde-mobile", "--target", "aarch64-linux-android",
        "--features", "app,tauri/custom-protocol", "--edges", "normal,build", "--prefix", "none",
    ], text=True))
    root = MOBILE / "gen/android"
    if not root.exists():
        subprocess.run([*tauri, "android", "init", "--ci", "--skip-targets-install", *overlay], check=True)
    prepare(root)
    subprocess.run([*tauri, "icon", "../../interface/public/icon.svg"], check=True)
    args = ["--debug"] if debug else []
    subprocess.run([*tauri, "android", "build", "--ci", "--apk", *args,
                    "--target", "aarch64", "--features", "app", *overlay, "--", "--locked"], check=True)

    variant = "debug" if debug else "release"
    apks = list((root / "app/build/outputs/apk").glob(f"**/{variant}/*.apk"))
    if len(apks) != 1 or (not debug and not apks[0].name.endswith("-unsigned.apk")):
        raise ValueError(f"Expected one {variant} APK, found {apks}")
    apk = apks[0]
    inspect_apk(apk, aapt, analyzer, debug, config)
    print(f"{apk}: {sha256(apk.read_bytes()).hexdigest()}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("variant", choices=("debug", "unsigned", "config", "sdk-packages"))
    variant = parser.parse_args().variant
    if variant == "config":
        print(json.dumps(version_config(WORKSPACE)))
    elif variant == "sdk-packages":
        print(*SDK_PACKAGES, sep="\n")
    else:
        build(variant == "debug")
