# Hushroom for Android — port plan (GPUI-native)

Status: **Phase 0 GO on Strategy A1 (`gpui 0.3.0` + `gpui-mobile`)**, revision 3 (measured on branch `spike/android-phase0`).
Goal: ship Hushroom on Android **keeping the current Rust + GPUI design** — no
Kotlin UI rewrite, no FFI bridge, no view-model DTO layer. Kotlin appears only
as thin OS glue (Activity hosting `gpui-mobile`, Android Keystore, FCM,
intents, and camera/audio bridges where needed). Distribution: APK via Zapp
(zapp.store) and/or Obtainium (GitHub releases as source). Play Store out of
scope for v1.

Lineage note: `hushroom` shares `src/`, most of `hushroom-core` and
`vendor/` with yapfast; `umbra` (mycelium-apps) is a sibling fork. The
"Umbra Android" comment in `md.rs` refers to paired devices in the
multi-device protocol (Staircase's Android app / a planned client) — no
Android client exists in the umbra repo. **Tradeoff**: migrating `src/` and
`vendor/anthos` to `gpui 0.3.0` + Rust `1.100.0` diverges from Yapfast's
pinned Zed rev (`f0fa51b`) until Yapfast migrates too.

## Strategy

Two independent workstreams:

- **A. GPUI on Android** — render existing `src/ui` + `vendor/anthos` on
  Android via `gpui 0.3.0` + `gpui-mobile` (Vulkan/wgpu).
- **B. Core on Android** — compile `hushroom-cordn` + `hushroom-core` for
  `aarch64-linux-android` and close the platform seams (Keystore, audio I/O,
  camera capture, FCM push, file picker/browser intents).

If A succeeds at runtime (Phase 1A APK boot + IME smoke test), B is a normal
platform-seam project. If A fails at runtime (e.g., Vulkan/IME/lifecycle
blockers on real devices), fall back to the Kotlin/Compose plan (see Fallback).

## The GPUI version gap — verdict

| Option | What it is | Measured verdict |
|---|---|---|
| **A1. Migrate to crates.io `gpui 0.3.0` + `gpui-mobile`** | Bump off pinned Zed monorepo rev (`f0fa51b`, gpui 0.2.2) onto crates.io `gpui = "=0.3.0"` + `gpui_platform = "=0.3.0"` (desktop) and `gpui-mobile` (Android via wgpu/Vulkan). | **CHOSEN (GO).** Breakage across 150k LOC (`src/` + `vendor/anthos` + `anthos-chess`) was a single API change (`cx.open_window` returning `Task`) across 6 files. Zero `anthos-text` IME or canvas breakage. Single unified `gpui 0.3.0` in `cargo tree`. |
| **A2. Port `gpui-mobile`'s Android backend onto pinned 0.2.2** | Keep current deps; fork Android backend onto `f0fa51b`. | **Rejected.** Unnecessary now that A1 migration is trivial. |
| **A3. Track upstream `gpui_platform_android` (zed-industries/gpui PR #330)** | Official backend by Zed staff (+8k LOC, `android-activity` + `gpui_renderer_wgpu`). | **Stalled** (no activity since Dec 17). Because A1 already moves us to `gpui 0.3.0`, adopting A3 later is a swap of the Android platform crate rather than another UI migration. |

## Phase 0 — measured results (branch `spike/android-phase0`)

All four Phase 0 gates were executed empirically on macOS with Rust `1.100.0`
and Android NDK r30 (`aarch64-linux-android`, API 26):

| Gate | Command / check | Result | Key findings |
|---|---|---|---|
| **1. GPUI 0.2.2 → 0.3.0 migration (host + Android UI kit)** | `cargo check --workspace` (host), `cargo run --bin hushroom -- --smoke-test`, `cargo test --bin hushroom`, `cargo check -p anthos-kit -p anthos-chess -p chess-core --target aarch64-linux-android` | **PASS** | Only **1 breaking GPUI API** (`cx.open_window` now returns `Task<Result<WindowHandle<V>>>` and requires `+ 'static` on the builder closure), fixed across 6 files (`vendor/anthos/anthos-base/src/{root,program}.rs`, `vendor/anthos/anthos-kit/src/lib.rs`, `src/ui.rs`, `src/ui/keychain_wait.rs`, `src/ui/store.rs`). Required `rust-toolchain.toml` `1.98.1` → `1.100.0` for `gpui-macros 0.3.0`. Non-GPUI `zed.git` crates in `anthos-text`/`anthos-syntax`/`anthos-buffer` (`rope`, `text`, `clock`, `streaming_diff`, `sum_tree`, `collections`, `ztracing`) coexist cleanly without pulling `gpui 0.2.2`. All 676 unit tests pass (`200` bin, `284` core, `183` cordn, `9` chess-core). Entire 96k LOC `anthos-kit` + `anthos-chess` compiles cleanly for `aarch64-linux-android` with 0 errors and 0 warnings. |
| **2. Feature split (`cordn` decoupled from `voice`)** | `cargo check --bin hushroom --no-default-features --features "desktop,cordn"` (host); `cargo check -p hushroom-cordn -p hushroom-core --no-default-features --features cordn --target aarch64-linux-android` | **PASS** | `cordn` no longer forces `voice` (`livekit`/`webrtc-sys`). Added `macros` to workspace `tokio` features (fixes latent `--no-default-features` break for `tokio::select!`). Gated `cordn_voice` and native `video.rs` C FFI on `all(feature = "cordn", feature = "voice")` with an `Infallible` unsupported fallback when voice is off. **Important coupling discovered**: `video.rs`/`video_player.rs` (used for both video attachments AND voice notes) compile `video.c` against `libwebrtc`'s bundled FFmpeg/libvpx/dav1d/libyuv headers inside `feature = "voice"`; a no-voice build therefore disables video and voice-note playback unless `voice` is enabled or a replacement decoder is added. |
| **3. Core Android cross-compile (no-voice)** | `cargo check -p hushroom-cordn -p hushroom-core --no-default-features --features cordn --target aarch64-linux-android` | **PASS (0 errors)** | Compiled in 36s with NDK r30 (`aarch64-linux-android26-clang`). `aws-lc-sys`, bundled `libsqlite3-sys`, `iana-time-zone` (`android_system_properties`), `rustls`, `reqwest`, `tokio-tungstenite`, `image`, and `resvg` all cross-compiled with zero source patches needed. (1 minor dead_code warning in `audio_io.rs` `Format` helpers because Android uses the `unsupported` backend.) |
| **4. Calls & native media Android cross-compile (`cordn,voice`)** | `cargo check -p hushroom-core --features cordn,voice --target aarch64-linux-android` | **PASS (0 errors)** | Compiled in 1m 15s with NDK r30. Prebuilt Android `libwebrtc` downloaded and built `libwebrtcsys-cxx.a` (9.95 MiB, including `android.o`, `android.rs.o`, `webrtc_jni.map`), `libhushroom_video.a` (174.8 KiB), and `libhushroom_picture.a` (7.9 KiB) cleanly! This strongly favors keeping **Rust `livekit` + `webrtc-sys` + `video.c`** on Android (so calls, video attachments, and voice notes all share one native pipeline), subject to verifying full `.so` linking, JNI init (`initialize_android`), Android camera capture, and Android audio I/O in Phase 1/2. |

**Phase 0 Verdict: GO on Strategy A1.** Proceed to Phase 1A (booting a minimal
Android APK with `gpui-mobile` + `anthos-kit` to verify runtime Vulkan rendering,
IME/soft keyboard, and `.so` linking) before investing in full UI refactoring.

### Remaining Phase 0 / Pre-Phase-1 hygiene notes

- **Unused Cargo patches**: migrating to `gpui 0.3.0` makes the `async-task`
  patch in `Cargo.toml` unused (in addition to the pre-existing unused
  `calloop` patch). Clean up before merging to `main`.
- **Dependency audit (`deny.toml`)**: `deny.toml` sets `unknown-git = "deny"`
  and only allows `zed-industries` and `gfx-rs`. `gpui-mobile` is git-only
  (not on crates.io), so consuming `itsbalamurali/gpui-mobile` will require
  either vendoring it or adding it to `deny.toml`'s allowlist.
- **CI / MSRV**: bumping `rust-toolchain.toml` to `1.100.0` moves all desktop
  CI and release workflows; verify Linux/Windows runners build cleanly on
  `1.100.0` before merging `gpui 0.3.0` to `main`.

## Phase 1 — Android bring-up

### Phase 1A — Runtime proof-of-life (do first)
- Add `cargo-ndk` + minimal Gradle Android shell (`arm64-v8a` for real devices,
  `x86_64` for emulators; skip 32-bit `armv7`) hosting `gpui-mobile`'s
  `GpuiInputActivity` / Vulkan surface and linking `libhushroom.so`.
- Verify full dynamic library linking (both no-voice and `cordn,voice` with
  `libwebrtc` + `webrtc_jni.map`).
- Test **Android IME / soft-keyboard focus** immediately: `src/ui/views/mod.rs`
  currently refocuses `self.focus` whenever nothing is focused (so desktop
  shortcuts always work). Verify this doesn't fight `GpuiInputActivity` or
  randomly dismiss/pop the soft keyboard on Android.
- Bundle bitmap Noto Color Emoji (GPUI cannot rasterize COLRv1 emoji on
  Android; `gpui-mobile` documents the bitmap font setup).

### Phase 1B — Desktop-shell excision & core platform seams
- **Desktop-only modules behind `#[cfg(not(target_os = "android"))]`** (or a
  `mobile` feature):
  - Top-level: `tray.rs`, `autostart.rs`, `desktop_entry.rs`, `instance.rs`,
    `graphics.rs`, `icon.rs`, `update*.rs` (updates come via Obtainium/Zapp),
    `keybinds.rs`.
  - Direct coupling inside `src/ui/` that must be abstracted:
    - `rfd::FileDialog` in `src/ui/views/common.rs` → route to `gpui-mobile`
      `GpuiPathPicker` / GPUI file prompts.
    - `webbrowser::open` in `src/ui/browser.rs` → Android `ACTION_VIEW` intent.
    - `crate::keybinds` references in `src/ui/layout_prefs.rs` and
      `src/ui/views/mod.rs`.
    - `crate::update` references in `src/ui/updates.rs` and
      `src/ui/views/settings/preferences.rs`.
- **Android Keystore (NOT `gpui-mobile::local_auth`)**:
  - `gpui-mobile::local_auth` wraps `BiometricPrompt` only — it does **not**
    provide Android Keystore sealing.
  - Write a thin Kotlin/JNI Android Keystore helper that generates/unseals a
    32-byte key and passes it to Rust `device_key::install()` at startup.
    (`AccountSigner::Nip46` remote signing also works with no local key.)
- **Data directory**: `directories::ProjectDirs` returns `None` on Android;
  pass Android `context.filesDir` explicitly into `Backend::start(root)`.
- **Deep links**: `protocol.rs` → Android intent filters + `onNewIntent` (or
  `gpui-mobile::deeplink`).
- **Audio I/O (`crates/hushroom-core/src/audio_io.rs`)**:
  - Android currently compiles to `audio_io::unsupported`, which makes all
    in-app sounds, ringtones, voice notes, and video audio silent.
  - Implement an `audio_io::android` backend (AAudio/Oboe via Rust `oboe` or
    Android `AudioTrack`/`AudioRecord` over JNI) so sounds, voice notes, and
    video playback work even before/outside calls.

### Phase 1C — Android UI & Settings adaptation
Good news: `vendor/anthos/anthos-base` already ships `PlatformFlavor::AndroidNative`,
`InputModality::TouchPrimary`, `HostWindowInsets` (safe areas), predictive-back
choreography hooks, haptics bridge, and compact/medium/expanded viewport
classes; `src/ui/layout_prefs.rs` already defines `TOUCH_PRIMARY` and
touch-aware `EnterKey::Auto`; and `src/ui/views/mod.rs` + `sidebar.rs` already
collapse the rail+sidebar below `760px` (`is_compact_shell_width`) into an
edge-left `ModalPortal` drawer (`render_compact_navigation_drawer`).

Concrete UI changes needed for phone viewports:
- **Top window bar (`src/ui/views/window_bar.rs`)**: strip min/max/close
  controls, all `WindowControlArea::Drag` regions, desktop update pill, and
  `⌘K` keyboard hint (keep the quick-switcher button itself); enlarge 24px
  buttons to 44–48px touch targets; apply `HostWindowInsets` top safe-area
  padding; wire back navigation to Android predictive-back.
- **Bottom telemetry `StatusBar` (`src/ui/views/window_bar.rs`)**: packs 7
  horizontal telemetry pills into 26px — hide/default off on Android.
- **Compact navigation (`src/ui/views/mod.rs`, `sidebar.rs`, `rail.rs`)**:
  polish the existing `<760px` navigation drawer for touch ergonomics, gesture
  dismissal, and safe-area insets (or replace with bottom tabs if preferred).
- **Fixed-width popovers & panels**: Theme Studio `348px` `Popover` in
  `window_bar.rs` and `340px`/`360px` fixed-width controls in
  `settings/appearance.rs` must clamp to viewport width on narrow screens.
- **Settings sections (`src/ui/views/settings/`)** — follow existing
  `DESKTOP_ALERTS` / `TRAY_ICON` cfg-filtering pattern:
  - *Keep*: My Account, Coordinators, Key Packages, Relays & Media, Messages &
    Media (Enter-key row already touch-aware).
  - *Trim*: Appearance (hide `Show Bottom Telemetry Status Bar`, `UI Zoom Scale`
    desktop shortcut hints, `Sidebar Layout`; fix narrow-screen widths); Sounds
    (keep sound-set selection once `audio_io::android` works); About (hide
    desktop self-updater rows).
  - *Hide on Android*: Keybinds; most of Advanced (native title bar, multiple
    windows, autostart, "Open Data Folder" — keep only media-cache clearing);
    Voice & Video desktop device-picker rows (adapt to Android audio route /
    permissions when calls ship).
  - *Rewrite for Android*: Notifications (FCM / Android notification channels).

Exit: the real Hushroom UI boots on an Android arm64 device/emulator, signs in
with Keystore-sealed storage, lists rooms, sends/receives encrypted Cordn
messages, and respects soft keyboard + safe areas.

### Phase 1 self-review findings (post-`4567a9f8`)

- **File save/export is a silent no-op for the user**: gpui-mobile's
  `prompt_for_new_path` is an unimplemented stub that always returns `Ok(None)`,
  so `save_file_async`'s Android fallback writes `<data-dir>/downloads/<name>`
  into app-private storage — unreachable from any file manager, and
  `open_with_system`/`reveal_path` are stubs too. Affects Save Attachment,
  image/avatar/theme/group export. Phase 2 fix: SAF `CREATE_DOCUMENT` via a
  `platform_hooks` bridge (or FileProvider + share sheet).
- **Toolchain drift**: `rust-toolchain.toml` is `1.100.0` (needed by the
  gpui-mobile dep tree) while CI still pins `1.98.1`; the `mobile` feature is
  not CI-built so risk is low, but reconcile before Phase 3 CI work.
- **Verify during calls work**: `hushroom_core::init_android_webrtc` (the Rust
  fn taking a `Context` jobject) is currently unused — context init goes through
  Java `ContextUtils.initialize` reflection only. Check whether webrtc-sys also
  needs the context for hardware codecs once calls run.
- `POST_NOTIFICATIONS` is declared but the runtime permission request flow is
  still pending; image clipboard copy and clipboard image paste are logged
  stubs; `abiFilters` is arm64-v8a only (no x86_64 emulator support).

## Phase 2 — Platform parity (Media, Calls, Push, Lifecycle)

- **Media** — **DONE, verified on emulator (API 35)**:
  - Images: already pure Rust (`image`/`resvg`) — works out of the box.
  - Video attachments & voice notes: `video_android.c`
    (`MediaExtractor` + `MediaCodec`, one extractor/codec per track) behind
    `Video::open_path`, wired through `video_player.rs`'s path fallback and
    `audio_io`'s AAudio output. The Android `libwebrtc` archive lacks the
    FFmpeg/dav1d/libvpx pieces `video.c` needs, so the FFmpeg backend stays
    desktop-only; `Video::open` (streaming) is cfg'd out on Android and
    `open_path` is the decoder. Verified via the `play_media <path>` dbg
    command: H.264+AAC mp4, AAC-only m4a (audio-only → `decode_sound`/HELD
    contract), and VP9+Opus webm all decode pictures (NV12→RGBA), interleaved
    f32 sound, and seek; the full `video_player::play` pipeline reports
    `Opened`/`Finished` and streams frames through `frames::Frames`.
    (Note: `gpui-mobile`'s `video_player` package wraps Android `MediaPlayer`
    as a `GpuiPlatformView` overlay above the Vulkan surface, so GPUI
    modals/drawers cannot layer over it and it does not plug into encrypted
    `Download` streams — the Rust decoder was the right call regardless.)
- **Calls (LiveKit E2EE)**:
  - Phase 0 proved `livekit` + `webrtc-sys` compiles cleanly for
    `aarch64-linux-android` with `android.o` / `webrtc_jni.map`.
  - Remaining work to enable calls in Rust: call `webrtc-sys`'s Android JNI
    initializer (`initialize_android`) from `JNI_OnLoad` / Activity startup;
    implement an Android Camera2/CameraX frame producer feeding
    `NativeVideoSource` (note: `gpui-mobile`'s `camera` package is a preview
    platform view, not a LiveKit frame producer); run an Android foreground
    service (`MICROPHONE` / `CAMERA` / `MEDIA_PLAYBACK` type) during active
    calls; handle audio focus & Bluetooth/speakerphone routing.
  - Fallback for calls only: LiveKit Android Kotlin SDK fed Rust `CallKeys`
    over JNI if `livekit-rust` Android runtime audio/camera proves brittle.
- **Notifications & background sync**:
  - `gpui-mobile::notifications` covers local notifications only — it does not
    cover FCM or background wake.
  - Wire FCM high-priority data messages (or UnifiedPush for de-Googled
    Obtainium/Zapp users) → wake Rust sync → decrypt → post local notification
    via `NotificationManager`. WorkManager periodic poll as doze fallback.
- **Lifecycle & adaptive layout** (verified on emulator, API 35):
  - Rotation/foldables/split-screen/dark-mode: `configChanges` covers all of
    them, so no activity restart; gpui-mobile re-creates the surface in place
    (`TerminateWindow` → `InitWindow` "reinitialised existing window") and the
    Anthos viewport flips narrow↔wide correctly.
  - Backgrounding/doze: rendering stops (`set_active(false)`), the tokio
    backend keeps running, cordn reconnects by itself; forced deep-idle test
    stayed `online` throughout.
  - Process death: cold start auto-restores the last account
    (`startup_account` → `Action::Restore`) and reconnects; a signed-out
    launch correctly lands on the sign-in screen with saved accounts.
  - Resume navigation: notification taps carry `hushroom_room` →
    `HushroomActivity` → `nativeOnRoomTap` → pending queue → `Action::Open`
    once the room is listed; warm deep links go through
    `deeplink::set_deep_link_handler` → `handle_external_link`.
  - Known limits: a swipe-away during a call still drops it (activity
    `Destroy` → `process::exit`, and gpui-mobile cannot re-attach a surface to
    a headless loop); `SaveState`/`LowMemory` are log-only upstream; UI state
    (selected room, scroll) is not persisted across process death — same as
    desktop.

## Phase 3 — Distribution

- Release signing: `android/key.properties` (gitignored) + `signingConfigs`
  in `app/build.gradle.kts`; without it release builds stay unsigned.
- Versioning: `versionCode = major*1e6 + minor*1e3 + patch`,
  `versionName` = crate version, both read from root `Cargo.toml` (CI syncs
  it to the release tag first).
- ABI: `arm64-v8a` only — one universal APK, also satisfies a future Zapstore
  listing.
- Size: release `.so` is ~74 MB stripped; `useLegacyPackaging` compresses it
  inside the APK → ~41 MB download (was 349 MB debug / 86 MB uncompressed).
- CI: `release.yml` gained an `android` job (parallel to the desktop matrix,
  `continue-on-error`) → signed `Hushroom-<ver>-android-arm64.apk` attached to
  the same GitHub Release. Manual dispatches get `desktop`/`android`
  checkboxes to build a subset; tag pushes build everything.
- Early testing: tag `vX.Y.Z-rc.N` → GitHub **prerelease** (auto-detected
  from the `-` suffix); testers sideload the APK directly — no store needed.
  Obtainium works too (repo URL + "include prereleases"), Zapstore deferred.

## Fallback — if Phase 1A runtime GPUI fails

Revert to the Kotlin/Compose plan (revision 1 of this doc):
`crates/hushroom-android` cdylib exposing `Command`/`Event` + per-screen
`ReadModel` JSON snapshots over JNI; Compose UI as a mobile-scoped subset;
calls via LiveKit Android SDK with Rust `CallKeys` over JNI. Costs the UI
rewrite but keeps 100% of the protocol core (already verified compiling for
`aarch64-linux-android` in Phase 0). Everything in Keystore, FCM, audio, and
distribution is shared between both paths.

## Risks (updated post-Phase 0)

- ~~**`gpui 0.2.2 → 0.3.0` drift**~~ — **retired** (measured: 1 API change,
  6 files, all 676 host tests green, `anthos-kit` compiles for Android).
- ~~**Core & `libwebrtc` cross-compile**~~ — **retired** (both no-voice and
  `cordn,voice` compile cleanly for `aarch64-linux-android` under NDK r30).
- **Runtime `gpui-mobile` maturity (now #1 risk)** — Vulkan surface lifecycle
  across `onPause`/`onResume`, `GpuiInputActivity` CJK/IME behavior with
  Hushroom's focus management, touch scrolling/gestures, and single-maintainer
  upstream bus factor. Phase 1A validates this before heavy UI work.
- **Android audio/camera/call runtime** — `audio_io` needs a real Android
  backend, and `livekit-rust` Android camera capture + foreground service +
  Bluetooth audio routing still require real-device testing.
- **Yapfast lineage divergence** — moving `src/` + `vendor/anthos` to
  `gpui 0.3.0` + Rust `1.100.0` complicates cherry-picking from Yapfast until
  Yapfast upgrades as well.
- **Process death / doze / push without Play Services** — Obtainium/Zapp users
  often run de-Googled Android (GrapheneOS/microG); consider UnifiedPush
  alongside FCM.

## Open decisions

- **Phase 1A gate**: keep `gpui 0.3.0` + feature split on a branch until
  Phase 1A boots on an Android emulator/device, or merge the GPUI `0.3.0` +
  feature split to `main` now (requires Linux/Windows CI verification on Rust
  `1.100.0` and deciding on Yapfast sync)?
- **Android `voice` in v1**: ship v1 with `cordn,voice` linked (giving video
  attachments + voice notes + calls foundation from day 1, at the cost of
  `libwebrtc` APK size) vs shipping a slim text+image no-voice v1 first?
- **Sign-in**: local keys sealed by Android Keystore (desktop parity) vs
  `AccountSigner::Nip46` remote signer (both supported).
- **Push transport**: FCM only vs FCM + UnifiedPush for Zapp/Obtainium users.
- **ABIs**: `arm64-v8a` (+ `x86_64` for emulator testing); drop 32-bit `armv7`.
