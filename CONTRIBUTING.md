# Contributing to DroidBridge

Thanks for your interest! Bug reports, device reports and pull requests are all welcome.

## Reporting bugs

Open an issue with the bug report template. Device facts matter a lot for this project: model,
Android version, ROM, and which edition you use (DroidBridge with or without Shizuku, or the root
edition with Magisk, KernelSU or APatch). The in-app
**Settings → Diagnostics → Export diagnostics** file is the most useful attachment; check it before
sharing and remove anything you consider private.

If DroidBridge was stopped in the background, run this before rebooting and attach the output:

```bash
adb shell dumpsys activity exit-info com.droidbridge.standalone
```

## Project layout

| Path | What lives there |
|---|---|
| `standalone/` | The DroidBridge app (Kotlin, Jetpack Compose), its `:runtime` service process and device tests |
| `root-frontend/` | The DroidBridge Root app, which shows and configures the root daemon, and the module build |
| `ui-common/` | Screens and product models both apps share |
| `rust/crates/runtime` | The Runtime core and the MCP facade shared by both editions |
| `rust/crates/app_native` | JNI library for the App-hosted Runtime and the ChatGPT tunnel client |
| `rust/crates/daemon`, `supervisor` | The root daemon and its supervisor shipped in the Magisk module |
| `rust/crates/contract`, `domain`, `persistence` | Public contract, admission rules and the canonical store |
| `go/tsnet-helper/` | Embedded Tailscale (`tsnet`) helper binary for Remote Access |
| `magisk/` | Magisk module scripts and the framework helper sources |
| `tools/` | Release tooling, notice generation and toolchain checks |

## Building

The toolchain is pinned and works on Windows and Linux, with PowerShell 7 on both:

1. Install JDK 17, the Android SDK (platforms 33 to 36 and 37.0, Build Tools 36.0.0,
   NDK 29.0.14206865, CMake 3.31.6), Rust 1.98.0, `cargo-ndk` 4.1.2 and Go 1.27.5. On Linux also
   install `flex` 2.6.4 and `bison` 3.8.2, as Ubuntu 24.04 packages them.
2. Set `sdk.dir` in `local.properties`.
3. Build libpcap once: `pwsh tools/build-libpcap.ps1`.
4. Check the toolchain: `pwsh tools/check-toolchain.ps1`.
5. Build: `./gradlew :standalone:assembleDebug :root-frontend:assembleDebugMagiskModule`.

Debug builds install next to release installs: the app as `com.droidbridge.standalone.debug`, and
the root edition as the `droidbridge_debug` module with `com.droidbridge.root.debug`.

## Before sending a pull request

```bash
pwsh tools/check-tests.ps1
```

It runs what the release check runs, and needs the toolchain above. The parts, to run one alone:

```bash
pwsh tools/check-architecture.ps1
pwsh tools/check-dependency-policy.ps1
pwsh tools/test-notice-dependencies.ps1
python -m unittest discover -s tools -p "test_*.py"
./gradlew :ui-common:testDebugUnitTest :standalone:testDebugUnitTest :ui-common:lintDebug :standalone:lintDebug :root-frontend:lintDebug
cd go/tsnet-helper && go test ./...
cd rust
cargo test --locked --workspace
cargo ndk -t arm64-v8a --platform 33 clippy --locked -p daemon -p app_native --all-targets --features daemon/debug-module -- -D warnings
cargo ndk -t arm64-v8a --platform 33 clippy --locked -p runtime -- -D warnings
```

- Keep changes focused, and match the style of the surrounding code.
- Add or update tests with behavior changes. Device-only behavior belongs in `standalone/src/androidTest`.
- Never commit secrets, API keys, tunnel IDs, keystores or device dumps.
- User-visible strings go in `values/strings.xml`, `values-zh-rCN/strings.xml` and `values-ja/strings.xml`.

By contributing you agree that your contribution is licensed under the Apache License 2.0.
