# Release Fronde

The root workspace has one version. A release has one tag (`vX.Y.Z`) and one GitHub Release.
No crate goes to a registry. The standalone component SDK and the components keep their own
versions.

## Test a build

Open a pull request or run **CI** manually in Actions. This workflow has read access only.
It runs `mise run check`, desktop lint, the documentation build and the packaging tests. Ubuntu
prepares the web interface, calendar component and pinned CPython for WASI with its standard
library and time zone data. Every native job gets those same files **before** compiling:
the node and the desktop app approve the calendar by the hashes that the build embeds.

Download the `packages-<target>` artifact for your machine. It lasts seven days. These are the
targets and the outputs expected when every build passes:

| Runner | Rust target | Node and central (separate archives) | Desktop |
| --- | --- | --- | --- |
| Ubuntu 24.04 | `x86_64-unknown-linux-gnu` | `.tar.gz` | `.deb`, `.AppImage`, `.rpm` |
| macOS 15, Apple silicon | `aarch64-apple-darwin` | `.tar.gz` | `.dmg` |
| macOS 15, Intel | `x86_64-apple-darwin` | `.tar.gz` | `.dmg` |
| Windows 2025 | `x86_64-pc-windows-msvc` | `.zip` | NSIS `-setup.exe` |

Before creating `target/packages`, the packaging script checks that the node and central
binaries in `target/release` resolve to non-empty regular files.

Before upload, the Linux job checks the SHA-256 sums of both CLI archives and compares the
executables inside with the native build. It runs the
[cold restore tests](../reference/data-directory.md#back-up-and-restore-fronde)
with just those executables in a temporary directory, not the web or desktop app.

**The desktop RPM is experimental.** Before upload, the Linux job checks the package name,
version, release, architecture, key file paths and declared GTK and WebKitGTK dependencies.
It does not install the package or test a Fedora desktop.

**macOS and Windows are experimental.** Agents on those systems have your user's file and
network access. Only Linux has [agent confinement](../explanation/security.md#where-the-agent-runs).
The application has XDG autostart on Linux, not native autostart elsewhere. CI checks the three
programs' versions, not a graphical login or an agent session. There is no trusted code signature,
notarization or automatic update. macOS uses only a local ad-hoc identity. A mobile client would
connect to a remote node; these builds do not ship a node for Android or iOS.

Each artifact has a `SHA256SUMS-<target>` file. On a release the combined file is `SHA256SUMS`.
Compare the hash of your download with its line in that file: `sha256sum FILE` on Linux,
`shasum -a 256 FILE` on macOS, or `Get-FileHash FILE` in PowerShell. A checksum detects damaged
downloads, not a compromised publisher.

- **Node:** unpack `fronde-v…` and start in the extracted directory so the chat finds
  `interface/dist`. The calendar and its manifest sit in `components` beside the executable.
  To [enable Python](enable-python.md), set `[python] dir = "python"` if the configuration
  is in that directory. Otherwise use the full path. Install the agent programs separately.
- **Central:** unpack `fronde-central-v…` and [configure it](set-up-a-central.md).
  The relay needs neither the web interface nor the agent programs.
- **Desktop:** choose the installer, not a command archive. It includes the node and its resources,
  not the agent programs. See [installation on Linux](install-the-desktop-application.md).

To test the archive layout locally without a native build, run
`python3 .github/scripts/test_package.py` with Python 3.11 or newer.

## Publish from main

1. Allow GitHub Actions to create pull requests in the repository's **Settings → Actions →
   General**. Protect `main` and release tags. No personal token, Cargo token or signing key is
   needed.
2. On a push to `main`, [Release-plz](https://release-plz.dev/docs/config#the-git_only-field)
   proposes the version, lock file and root changelog in a `release-plz-…` pull request. The
   first release uses the current workspace version. Release-plz tracks files in the Rust
   packages: a change only to the web interface or a standalone component does not by itself
   trigger a bump. Include those changes in the notes when reviewing the next release PR.
3. Review the version and notes. Approve the bot's workflow runs if GitHub asks. Merge that PR
   only when ready to publish. The **Release** workflow checks the bot, source repository,
   branch and merge SHA, then calls **CI** again on that exact commit. It never uses a PR's
   artifacts and does not depend on a tag push triggering a second workflow.
4. After all four builds pass, a job with no checkout verifies the 14 files against the four
   checksum lists and matches the changelog heading to the version. It creates the tag at the
   tested commit and uploads the files and `SHA256SUMS` to one release.

If a build fails before tagging, rerun the failed jobs on that merge. If the upload fails,
check for a partial draft first. Resolve that draft before retrying; the workflow will not
move an existing tag or overwrite a published release. Keep the release run's artifacts:
after they expire, rerun the whole workflow on the same commit.
