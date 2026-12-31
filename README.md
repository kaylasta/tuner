# Songtune

Songtune is a native Rust desktop application built with Tauri.

Rooms use Iroh peer-to-peer QUIC connections with public relay fallback. Players join
with a six-character room code; no LAN discovery, dedicated relay setup, or port
forwarding is required.

## Run

```powershell
npm run dev
```

## Export for Windows

Build a standalone executable and Windows installers:

```powershell
npm run build
```

Generated files:

- Standalone app: `target\release\song-tune.exe`
- NSIS installer: `target\release\bundle\nsis\Songtune_0.1.0_x64-setup.exe`
- MSI installer: `target\release\bundle\msi\Songtune_0.1.0_x64_en-US.msi`

## Features

- Classic one-DJ rounds
- Pass the Mic rounds
- Timed song selection
- Sequential song playback
- Room-code multiplayer
- Song search and preview audio
- Guessing and score tracking

## Networking

The room code deterministically identifies the host endpoint. Iroh establishes direct
connections when possible and falls back to public relay infrastructure when needed.