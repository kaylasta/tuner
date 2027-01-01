# tuner

**tuner** is a multiplayer music guessing game for Windows, built with Rust and Tauri.

Create or join a room with a six-character code, choose songs, and compete in timed rounds with friends. tuner uses Iroh peer-to-peer QUIC connections with public relay fallback, so players do not need LAN discovery, dedicated relay setup, or port forwarding.

<p>
  <a href="https://github.com/kaylasta/song-tune/releases/latest">
    <img src="https://img.shields.io/badge/Download-Latest%20Release-5A67D8?style=for-the-badge" alt="Download the latest tuner release">
  </a>
</p>

## Features

- **Classic rounds** - One DJ selects and plays songs for everyone to guess.
- **Pass the Mic rounds** - Players take turns choosing songs.
- **Timed selection** - Keep every round moving with song-selection timers.
- **Sequential playback** - Hear each song in a consistent, predictable order.
- **Room-code multiplayer** - Join a room quickly using a six-character code.
- **Song search and preview** - Find songs and preview tracks before adding them.
- **Guessing and scoring** - Submit guesses and track scores throughout the game.

## Download

Official desktop builds are distributed through [GitHub Releases](https://github.com/kaylasta/song-tune/releases).

1. Open the [latest release](https://github.com/kaylasta/song-tune/releases/latest).
2. Download the Windows installer for the latest version.
3. Run the installer and launch **tuner** from the Start menu or desktop shortcut.

> **Windows:** Prebuilt releases are designed for Windows. An antivirus or SmartScreen warning may appear.

For the most recent development build, use the build instructions below.

## Development

### Prerequisites

- [Node.js](https://nodejs.org/) and npm
- [Rust](https://www.rust-lang.org/tools/install) with Cargo
- Windows development tools supported by Tauri

### Run locally

Install the npm dependencies once, then start tuner in development mode:

```powershell
npm install
npm run dev
```

### Build for Windows

Create a production build and Windows installers:

```powershell
npm run build
```

The build output is generated under `target\release`:

- Standalone executable: `target\release\tuner.exe`
- Windows installers: `target\release\bundle\`

Installer bundles may include NSIS and MSI packages, depending on the local Tauri build configuration and available build tools.


## Contributing

Contributions are welcome. Before submitting a change:

1. Create a focused branch.
2. Run the app locally and verify the affected game flow.
3. Run `npm run build` before opening a pull request.

Please include a clear description of the problem, implementation, and any manual test steps in your pull request.