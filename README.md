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
```
song-tune
├─ build.rs
├─ Cargo.lock
├─ Cargo.toml
├─ gen
├─ icons
│  ├─ 128x128.png
│  ├─ 128x128@2x.png
│  ├─ 32x32.png
│  ├─ 64x64.png
│  ├─ android
│  │  ├─ mipmap-anydpi-v26
│  │  │  └─ ic_launcher.xml
│  │  ├─ mipmap-hdpi
│  │  │  ├─ ic_launcher.png
│  │  │  ├─ ic_launcher_foreground.png
│  │  │  └─ ic_launcher_round.png
│  │  ├─ mipmap-mdpi
│  │  │  ├─ ic_launcher.png
│  │  │  ├─ ic_launcher_foreground.png
│  │  │  └─ ic_launcher_round.png
│  │  ├─ mipmap-xhdpi
│  │  │  ├─ ic_launcher.png
│  │  │  ├─ ic_launcher_foreground.png
│  │  │  └─ ic_launcher_round.png
│  │  ├─ mipmap-xxhdpi
│  │  │  ├─ ic_launcher.png
│  │  │  ├─ ic_launcher_foreground.png
│  │  │  └─ ic_launcher_round.png
│  │  ├─ mipmap-xxxhdpi
│  │  │  ├─ ic_launcher.png
│  │  │  ├─ ic_launcher_foreground.png
│  │  │  └─ ic_launcher_round.png
│  │  └─ values
│  │     └─ ic_launcher_background.xml
│  ├─ icon.icns
│  ├─ icon.ico
│  ├─ icon.png
│  ├─ ios
│  │  ├─ AppIcon-20x20@1x.png
│  │  ├─ AppIcon-20x20@2x-1.png
│  │  ├─ AppIcon-20x20@2x.png
│  │  ├─ AppIcon-20x20@3x.png
│  │  ├─ AppIcon-29x29@1x.png
│  │  ├─ AppIcon-29x29@2x-1.png
│  │  ├─ AppIcon-29x29@2x.png
│  │  ├─ AppIcon-29x29@3x.png
│  │  ├─ AppIcon-40x40@1x.png
│  │  ├─ AppIcon-40x40@2x-1.png
│  │  ├─ AppIcon-40x40@2x.png
│  │  ├─ AppIcon-40x40@3x.png
│  │  ├─ AppIcon-512@2x.png
│  │  ├─ AppIcon-60x60@2x.png
│  │  ├─ AppIcon-60x60@3x.png
│  │  ├─ AppIcon-76x76@1x.png
│  │  ├─ AppIcon-76x76@2x.png
│  │  └─ AppIcon-83.5x83.5@2x.png
│  ├─ Square107x107Logo.png
│  ├─ Square142x142Logo.png
│  ├─ Square150x150Logo.png
│  ├─ Square284x284Logo.png
│  ├─ Square30x30Logo.png
│  ├─ Square310x310Logo.png
│  ├─ Square44x44Logo.png
│  ├─ Square71x71Logo.png
│  ├─ Square89x89Logo.png
│  └─ StoreLogo.png
├─ LICENSE
├─ package-lock.json
├─ package.json
├─ README.md
├─ src
│  └─ main.rs
└─ tauri.conf.json

```