# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.4] - 2026-12-19

Security patch release.

### Security

- Hardened the embedded signaling server: per-run sender authentication token
  restricted to loopback, rejection of browser-origin upgrades, constant-time
  pairing token checks with per-IP throttling/banning, bounded per-peer outbox
  and WebSocket frame sizes, handshake timeout, and input sanitization.
- Rejected duplicate/empty receiver identities instead of allowing connection
  eviction or spoofing; scoped sender mirror teardown to active target TVs.
- Hardened the Android receiver: confirmed sender endpoint display and identity
  binding, bounded NSD discovery maps/queues with resolve rate limiting,
  bounded/validated pending ICE candidates, signaling message size limits,
  socket timeouts, and coalesced main-thread dispatch.
- Hardened the sender app: DOM-based safe receiver rendering, Tauri CSP enabled
  with `withGlobalTauri` disabled, and Extended display parameter validation.
- Hardened core encoding/discovery: macOS frame stride/buffer validation with
  RAII pixel-buffer unlock, Windows encoder parameter validation, bounded
  encode/flush drains and renegotiations, safe output-sample reading, and mDNS
  TXT/instance validation.
- Documented the cleartext `ws://` signaling limitation for trusted-LAN use and
  removed Gatekeeper/SmartScreen bypass recommendations from release docs.

### Added

- Build provenance attestations for release artifacts and verification steps
  using `gh attestation verify`.

### Fixed

- Receiver UI now displays the resolved sender `host:port` and asks the user to
  re-select if the endpoint changes before connecting.

## [0.1.3] - 2026-12-13

### Added

- Select multiple paired TVs to receive the same physical display.
- Opt-in forwarding of a limited set of TV remote keys to macOS, gated by the
  macOS post-event permission and disabled by default.
- Experimental pure-wireless virtual display mode on macOS.

### Changed

- Keep ScreenCaptureKit frame slots isolated per stream so concurrent mirror
  receivers do not consume each other's frames.
- Add online/active/mirror validation and bounded display enumeration retries
  for the experimental virtual display.
- Attach a SHA-256 manifest to GitHub Release assets.

### Known limitations

- Extended mode remains experimental and currently supports one TV per session.
- Multi-TV video and remote keyboard input still need end-to-end validation on
  physical receiver devices.
- Release artifacts remain unsigned/adhoc; see `RELEASE.md`.

## [0.1.2] - 2026-12-11

### Changed

- Redesigned the sender and Android TV interfaces around the Tembaga graphite,
  copper, and patina palette, with responsive sender layouts and clearer remote
  focus states.
- Added a shared WDT monitor-and-signal mark to the sender, desktop app bundle,
  Android TV app, and TV launcher banner.

### Fixed

- Keep the sender help dialog usable in browser preview without the native
  Tauri bridge, and show a localized firewall fallback instead of a raw error.
- Give sender select controls a consistent chevron and reserved right padding.

## [0.1.1] - 2026-11-26

Maintenance release for the sender and receiver applications.

### Added

- Repository hardening for open source: `main` protected by a ruleset
  (pull request + code-owner review + required CI, maintainer-only bypass),
  `v*` tag creation restricted to the maintainer, third-party GitHub Actions
  pinned to commit SHAs, and Dependabot for cargo/npm/gradle/Actions.
- Security defaults: secret scanning with push protection, Dependabot
  alerts/security updates, and private vulnerability reporting.

### Changed

- Upgraded the WebRTC stack (`webrtc`/`rtc` 0.20 → 0.21, combined migration
  with `0.21` API adaptations); runtime pairing re-verified (macOS sender →
  Android TV receiver).
- Updated mDNS discovery dependencies, including fixes for Android clients
  whose known-answer TTL could suppress service announcements.
- Refreshed sender, receiver, and CI/build dependencies.

## [0.1.0] - 2026-09-28

First stable release of Wireless Display Tool: mirror a macOS/Windows screen to
an Android TV over the LAN via WebRTC.

Same feature set as `0.1.0-rc1`, plus:

### Added

- Documentation: English open-source README, project `LICENSE` (MIT), and
  community files (`CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`,
  issue/PR templates).

## [0.1.0-rc1] - 2026-09-28

First pre-release of Wireless Display Tool: mirror a macOS/Windows screen to an
Android TV over the LAN via WebRTC.

### Added

- **Rust core (`wdt-core`)** — screen capture (`ScreenCaptureKit` on macOS,
  `Windows.Graphics.Capture` on Windows), hardware H.264 encoding (VideoToolbox /
  Media Foundation), system audio capture (SCK audio / WASAPI loopback) encoded
  to Opus, mDNS advertising, and an embedded WebSocket signaling server
  (`axum` + `webrtc-rs`).
- **Sender app (Tauri, macOS/Windows)** — guided flow (**Target TV → Display →
  Audio → Start sharing**), QR pairing, help/diagnostics dialogs, capability-gated
  Extended and TV-audio, and per-TV persisted settings.
- **Receiver app (Android TV, Kotlin + libwebrtc)** — NSD discovery with manual
  `ip:port:token` fallback, fullscreen video render, Opus audio playback with
  audio focus, and device capability tier detection.
- **Video controls** — resolution (1080p/720p), frame rate (30/60 fps), and
  quality presets (Balanced / Sharp-text); letterbox scaling and a
  constant-quality encoder mode for sharper text.
- **Audio routing** — four user-facing routes: Laptop / TV / Both / Muted, with
  live switching that does not interrupt video.
- **Low-latency mode** (receiver, experimental) — trims the WebRTC video jitter
  buffer via a field trial; default off, applies on next app start.
- **Localization** — English/Indonesian UI on sender and receiver, following the
  system language, with CI parity guards.
- **Diagnostics export** — local JSON bundle with technical state only (no
  tokens, IPs, or credentials).
- **CI/CD** — GitHub Actions for formatting/tests on macOS (PR only), Windows
  core tests, and Android test/lint/assemble; a Release workflow producing a
  macOS universal `.dmg`, a Windows NSIS `.exe`, and a debug-signed Android
  `.apk`.

### Known limitations

- Windows sender is implemented and compile-verified but **not runtime-tested on
  real hardware**.
- End-to-end perceived latency is ~300 ms, dominated by the TV's render→panel
  path.
- Release artifacts are **unsigned/adhoc** (Gatekeeper/SmartScreen warnings;
  Android APK is debug-signed).
- Extended display remains experimental (macOS virtual display).
- TalkBack and glass-to-glass lip-sync are not yet verified.

[Unreleased]: https://github.com/tsanys/wireless-display-tool/compare/v0.1.4...HEAD
[0.1.4]: https://github.com/tsanys/wireless-display-tool/compare/v0.1.3...v0.1.4
[0.1.3]: https://github.com/tsanys/wireless-display-tool/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/tsanys/wireless-display-tool/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/tsanys/wireless-display-tool/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/tsanys/wireless-display-tool/releases/tag/v0.1.0
[0.1.0-rc1]: https://github.com/tsanys/wireless-display-tool/releases/tag/v0.1.0-rc1
