# Build the mobile client

This is a development client, not a released app. Unlike the
[desktop application](install-the-desktop-application.md), it does not start a node. Its local
screen asks which server to open. That server supplies sign-in and the existing React chat.
There is no second chat build, agent, provider SDK, Node.js runtime or CLI in the app.

## Test without a phone

Run these commands from the repository root with its Rust and Node.js versions and Python 3.11+:

```sh
cargo test --locked -p fronde-mobile
npm ci --prefix interface --ignore-scripts --no-audit --no-fund
node --test interface/scripts/mobile.test.mjs
python3 -B crates/mobile/android/test_build.py
```

These fixtures exercise the address chooser, accepted navigations, Tauri configuration and
Android project preparation. They do not connect to a node or exercise a system WebView.

For either platform, install [Tauri's prerequisites](https://v2.tauri.app/start/prerequisites/)
and the CLI from source with the Rust toolchain from `mise.toml`:

```sh
cargo install tauri-cli --version '=2.13.0' --locked
```

## Android on Linux

Use OpenJDK 21, the Android command-line tools and a current Android System WebView. Set
`JAVA_HOME` to the JDK and `ANDROID_HOME` to the SDK. Then run:

```sh
rustup target add aarch64-linux-android
export NDK_HOME="$ANDROID_HOME/ndk/29.0.14206865"
"$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" --channel=0 \
  'platform-tools' 'platforms;android-36' 'platforms;android-37.0' \
  'build-tools;36.0.0' 'ndk;29.0.14206865'
python3 crates/mobile/android/build.py debug
```

The app compiles and targets API 37. Google publishes its stable platform as
`platforms;android-37.0`, not `platforms;android-37`. Tauri's Android library still needs
API 36. We use [AGP 9.5's default Build Tools](https://developer.android.com/build/releases/agp-9-5-0-release-notes)
and the final [NDK r29](https://developer.android.com/ndk/downloads/revision_history).
Run `python3 crates/mobile/android/build.py sdk-packages` to print the CI package IDs.
If a local generated project still pins an older NDK, start in a clean checkout.

The script generates a disposable project in `crates/mobile/gen/android/`, applies the Android
privacy settings and builds one arm64 APK. For both variants, it checks the final APK manifest
against the minimum API in `tauri.conf.json` (26) and the target API (37). With
[APK Analyzer](https://developer.android.com/tools/apkanalyzer), it checks that the packaged
`<application>` explicitly sets `android:allowBackup` and `android:usesCleartextTraffic` to
`false`. These manifest checks do not test behavior on a device. The script also checks the
package ID, merged permissions, license and native library and prints the path and SHA-256.
It takes the app version from
`[workspace.package]` in the root `Cargo.toml`, passes it to Tauri and checks it against both
the APK manifest and the packaged Tauri configuration. For stable `X.Y.Z`, the Android code is
`X × 1000000 + Y × 1000 + Z`. The minor and patch parts must be at most 999, and the code must
be between 1 and 2,100,000,000. Pre-release identifiers and build metadata are not accepted.

Gradle uses its local debug key for `fr.anneraud.fronde.mobile.debug`. The script checks the
debuggable flag on both variants and runs [apksigner verify](https://developer.android.com/tools/apksigner)
on the debug APK before printing the digest. A valid signature does not establish who built the
app. Only install your own debug build. Never distribute it.

To prepare an unsigned release build in a clean checkout, use `unsigned` instead of `debug`.
No release key is needed. Use the script, not a bare `tauri android build`: the generated project
alone lacks the Android-specific controls. See the [CLI](https://v2.tauri.app/reference/cli/),
[sdkmanager](https://developer.android.com/tools/sdkmanager) and
[Gradle checksum verification](https://docs.gradle.org/current/userguide/gradle_wrapper.html).

## Check an Android build in CI

The **Check Android test APK** workflow builds one arm64 APK per run. Relevant pull requests
and default manual runs check an [unsigned APK](https://developer.android.com/studio/publish/app-signing),
which you cannot install.

To check debug signing, open **Actions → Check Android test APK → Run workflow** and select
**Build and verify a debug APK** (`debug`). Gradle uses the fresh runner's local debug key.
The script checks the `.debug` package ID and runs `apksigner verify` alongside the shared APK
checks. No release key is needed.

The workflow does not upload or cache the APK or key, publish a release or test a device.
For the device checks below, build the debug APK locally.

## Stage a debug build on Android

Use a clean arm64 test device with Android 8 (API 26) or later, USB debugging and an up-to-date
WebView. For F-Droid testing, use a device without Google Play services. Use only a test account
and synthetic data. After a successful `debug` build, list the devices with
[`adb`](https://developer.android.com/tools/adb):

```sh
adb="$ANDROID_HOME/platform-tools/adb"
"$adb" devices -l
```

Set `serial` to the intended test device's serial, and `apk` and `digest` to the path and SHA-256
from **that same build**. Check the digest immediately before installation:

```sh
printf '%s  %s\n' "${digest:?}" "${apk:?}" | sha256sum --check --strict - &&
  "$adb" -s "${serial:?}" install "$apk"
```

Open Fronde from the launcher and [check the connection](#check-the-connection). Test a direct
node and an already paired central separately. Confirm the launcher does not request camera,
microphone, location or local network permissions. Record the commit, APK digest, Android and
WebView versions and pass/fail for each check. Leave out device serials, addresses and sign-in
data. An install alone does not verify navigation or network behavior.

## iPhone Simulator on macOS

Use full Xcode with an iOS Simulator runtime, the Xcode command line tools, CocoaPods and
XcodeGen and Python 3.11+. Do not configure signing credentials. On Apple silicon:

```sh
rustup target add aarch64-apple-ios-sim
cd crates/mobile
config=$(python3 android/build.py config) || exit 1
cargo tauri ios init --ci --skip-targets-install --config "$config"
cargo tauri icon ../../interface/public/icon.svg
cargo tauri ios build --debug --ci --target aarch64-sim --no-sign --features app --config "$config" -- --locked
```

On Intel, use `x86_64-apple-ios` and `--target x86_64`. Keep the simulator target explicit.
[Tauri CLI 2.13.0](https://github.com/tauri-apps/tauri/blob/9379ff12ec0d87b969bb3e845acc5e34f19f5b31/crates/tauri-cli/src/mobile/ios/build.rs)
exports an unsigned simulator `.app`, not an IPA for an iPhone. The Android activity and
permissions do not apply to iOS.

## Check the connection

1. Open a test build. Enter the HTTPS address of a trusted [node](reverse-proxy.md), such as
   `https://desk.example.org`, or a [central](set-up-a-central.md), such as
   `https://home.example.org/central/`. Use a full DNS name or IPv4 address and an optional port.
   Do not paste credentials, a sign-in link or a handover URL.
2. Select **Vérifier l’adresse**. Check the full destination, including the port. **Modifier
   l’adresse** returns to the form. Only **Ouvrir** contacts the server.
3. Sign in on the server's own page. Check that the chat opens and an invalid TLS certificate
   does not offer a bypass. Use test pages to check redirects, normal links and links opening a
   new window (`target="_blank"`) cannot take you to another server. With an isolated central,
   try opening a machine and returning to the central before opening another.
4. On Android, press **Back** to see the current host without the path or query. Check that other
   apps cannot capture the window on a device that enforces
   [secure windows](https://developer.android.com/reference/android/view/WindowManager.LayoutParams#FLAG_SECURE).
   Sign out on the server before leaving a shared device. Closing the app is not signing out.

If the page does not load, check the certificate, proxy, network and VPN. This version does not
request [Android local network access](https://developer.android.com/privacy-and-security/local-network-permission).
On Android 17 and later a LAN-only address may be unreachable. Use a trusted HTTPS endpoint
reachable without that permission. To choose another address, fully stop and restart the app.

## Limits

The launcher does not save the address. The system WebView can retain site data, including
sessions and the web app's cache. The client does not export cookies or tokens to an agent.
It gives no [Tauri capabilities](https://v2.tauri.app/security/capabilities/) to remote pages.

Navigation is restricted to the chosen origin. Only an explicit central can also open a single
node on a matching UUID subdomain and port through the central's handover route. This is **not**
a network firewall. It does not filter page subresources or prevent a server receiving a request.
[Android's navigation callback](https://developer.android.com/reference/android/webkit/WebViewClient)
can skip form POSTs. An unexpected reported page load is replaced with a local warning, which
cannot undo a request. Use only a server you trust. External sign-in redirects are not supported.

Tauri's [new-window handler](https://docs.rs/tauri/2.13.0/tauri/webview/struct.WebviewWindowBuilder.html#method.on_new_window)
is not supported on Android or iOS. The Android activity configures its WebView separately to
disable automatic pop-ups and not open child windows. Redirect and new-window behavior still
needs testing in both system WebViews before distribution.
