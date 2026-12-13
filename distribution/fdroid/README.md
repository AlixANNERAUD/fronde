# Prepare an F-Droid submission

**Not submitted.** This is a disabled metadata draft, not a build recipe or evidence of
acceptance. Keep it separate from iOS, desktop releases and their signing keys.

## Before requesting review

- Confirm public access to the full up-to-date sources, the app ID and domain, a maintainer and
  the author's consent. Check the current [inclusion policy](https://f-droid.org/en/docs/Inclusion_Policy/).
  The published policy asks for at least three months of active public development or a documented
  exception (existing users, an author already maintaining F-Droid apps or an event-only app).
  A local Git history alone is not proof.
- Check the scope of the [Android license](../../crates/mobile/LICENSING.md) and
  [interface license](../../interface/LICENSING.md). Neither licenses the entire repository.
  Preserve the Lucide, Feather and shadcn notices. Audit the actual Rust, Gradle and web dependency
  licenses, including their transitive dependencies, and ship all required notices. Do not rely on
  just the package metadata or the fact that a library is hosted on Google Maven.
- Demonstrate a working app on a phone without Google Play Services. The Android-specific code
  protects the window against capture and offers a native host and navigation dialog on Back.
  Test both, plus sign-in, sign-out, origin restrictions (including redirects and new windows),
  isolated machines and failed TLS, on maintained system WebViews. A website wrapper alone is
  not enough. These controls have not yet been verified on a device. Follow the
  [debug staging steps](../../docs/src/how-to/build-the-mobile-client.md#stage-a-debug-build-on-android)
  and record results separately from the unsigned CI build.
- Explain that **Ouvrir** loads server-provided JavaScript, not a pinned copy of the interface.
  The user chooses the server. It can receive messages and selected files, store cookies and
  use external model providers. The app does not extract session credentials for agents. Check
  [network anti-features](https://f-droid.org/docs/Anti-Features/) against the actual public,
  self-hostable server and any proprietary services it promotes or requires.
- Review the merged release manifest, exported components, data handling and every packaged
  library. Only `INTERNET` is expected as a system permission. The AndroidX app-private receiver
  permission is separate. Reject any tracking, unlicensed binary, required GMS/Firebase library,
  embedded node, provider SDK or CLI. Do not suppress scanner findings with broad exceptions.

## Prove a source build

Follow the [mobile build guide](../../docs/src/how-to/build-the-mobile-client.md) in a clean
Linux checkout. Build the debug APK first. Then run:

```sh
cargo tree --locked -p fronde-mobile --features app,tauri/custom-protocol \
  --target aarch64-linux-android --edges normal,build --format '{p} {l}'
cargo tree --locked -p fronde-mobile --features app,tauri/custom-protocol \
  --target aarch64-linux-android --edges normal,no-proc-macro --format '{p} {l}'
python3 crates/mobile/android/build.py unsigned
cd crates/mobile/gen/android
./gradlew :app:dependencies --configuration universalReleaseRuntimeClasspath
```

`normal,build` includes build dependencies and procedural macros such as `cssparser-macros`.
`normal,no-proc-macro` follows only normal dependencies and skips procedural macros. A blank
`{l}` field can mean the crate declares a `license-file` in `Cargo.toml`. Read the file it
names. For `fronde-mobile`, this is [the Android license](../../crates/mobile/LICENSE).

Neither tree proves what ships in the APK. Inspect the APK and match its contents to the Rust
crates, Maven artifacts in the Gradle report and third-party notices. Audit the bundled launcher
and icon separately from the React interface served by the chosen server.

Record the exact commit, APK path, package, version name/code and SHA-256 printed or read with
`aapt dump badging`. The Android script checks the APK version against the root workspace version.
Use that exact version in the metadata. Inspect `apksigner verify` diagnostics: a nonzero exit
alone does not distinguish an absent signature from a broken APK. Do not use a debug APK here.
Compare two independent clean unsigned builds of the same commit, recording both hashes. Even
matching hashes are not proof of an [F-Droid rebuild](https://f-droid.org/en/docs/Reproducible_Builds/).
The script checks the Tauri 2.13.0 template's wrapper JAR, Gradle 9.9.2 distribution checksum
and Android Gradle plugin 9.5.2.
Use stable platforms `android-37.0` and `android-36`, Build Tools 36.0.0 and final NDK r29
(29.0.14206865). The app still targets 37 and the build checks the APK target and permissions.
These pins do **not** lock platform package revisions or every Maven artifact.

## Assemble the proposal only after verification

1. Check that the F-Droid build environment supports the pinned JDK, SDK, NDK, Gradle, Rust and
   source-built Tauri CLI. Resolve generated wrapper handling with the packager. Do not commit the
   generated project, SDKs, wrapper JAR, keys or APKs.
2. Complete [the draft](fr.anneraud.fronde.mobile.yml) in a local `fdroiddata` checkout under
   `metadata/`. Add a [Builds entry](https://f-droid.org/en/docs/Build_Metadata_Reference/) with
   the verified version and commit, `ndk: 29.0.14206865`, the tool setup, the unsigned command
   from the repository root and the exact relative `output` path. Set `NDK_HOME` from
   `ANDROID_NDK_HOME` there. Do not substitute a branch or invent a release tag.
3. Review the [Fastlane descriptions](../../fastlane/metadata/android/), add the licensed
   [icon](../../interface/public/icon-512.png) and real phone screenshots with test data.
   Check the [submission guide](https://f-droid.org/en/docs/Submitting_to_F-Droid_Quick_Start_Guide/).
4. Remove `Disabled` in the local candidate only after resolving the blockers. Run
   `fdroid rewritemeta`, `fdroid lint`, `fdroid scanner` and `fdroid build --server` for
   `fr.anneraud.fronde.mobile`. Review the logs and signing plan with the maintainer before any
   external submission.
