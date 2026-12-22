# Killa Kiwi

Pure-Rust desktop voice, 120 FPS hardware-accelerated streaming, and E2EE chat app designed for small friend groups with limited home upload bandwidth and zero port forwarding.

## Download (Windows)

Grab the latest Windows client directly from GitHub Releases:

- **Latest Release:** https://github.com/Matei2010/killa-kiwi/releases/latest
- **Direct `.exe` Download:** https://github.com/Matei2010/killa-kiwi/releases/latest/download/killa-client.exe

Once installed, `killa-client.exe` checks GitHub Releases automatically and offers a one-click **Download & Restart** update banner whenever a new version is published.

## Key Features

- **120 FPS Hardware-Accelerated Streaming:** AV1 / HEVC (H.265) / H.264 auto-probed per GPU via Windows Media Foundation with `MF_LOW_LATENCY` enabled, per-receiver FPS caps (`30 / 60 / 120`), PiP pop-out windows, and a 30s `.mkv` replay saver.
- **Zero-Port-Forward P2P + Adaptive 1x Relay Tree:** Simultaneous UDP hole punching keeps the streamer at `1x` upload while higher-upload peers relay encrypted datagrams directly.
- **Automatic 480p Server Relay Fallback:** When direct P2P cannot connect (e.g. strict Symmetric NAT / CGNAT), streams fall back seamlessly through the VPS capped at `848x480` and `15–30 FPS` (`~850 kbps`) to protect the monthly egress quota.
- **Studio Audio & Dual-Side AI Noise Cancellation:** 48 kHz pure-Rust Opus (`32–510 kbps`, mono/stereo) with `RNNoise` / `Killa Ultra` configurable independently on **both** sender and per-peer receiver, plus per-app game audio loopback (WASAPI Process Loopback).
- **End-to-End Encryption (E2EE):** X25519 + HKDF-SHA256 + ChaCha20-Poly1305 binding every 24-byte media routing header as AAD.
- **Background Audio Continuity:** Dedicated TX/RX media threads keep voice and audio playing even when the window is minimized.
- **Persistent 200 GiB Monthly Egress Tracker:** Tracked in SQLite on the server and shown in the client sidebar and telemetry HUD.
- **Three Killa Themes:** `Killa Kiwi Dark`, `Killa Dry (White)`, and `Killa Energy`.

## Building from Source

```powershell
# Windows client
cargo build --release -p killa-client

# Static Linux server (requires zig + cargo-zigbuild)
cargo zigbuild --release --target x86_64-unknown-linux-musl -p killa-server
```

## Releases & Auto-Updates

Every pushed tag matching `v*` (e.g. `v0.2.1`) triggers `.github/workflows/release.yml`, which builds `killa-client.exe` (Windows) and `killa-server-linux-x86_64` (Linux musl) and publishes them to GitHub Releases. Running clients detect the new release automatically and update in place.
