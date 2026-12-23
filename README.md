# Sync Your Ear Pods

[![Open Source](https://img.shields.io/badge/Open%20Source-100%25-brightgreen.svg)](https://opensource.org/)
[![Contributions Welcome](https://img.shields.io/badge/Contributions-Welcome-blue.svg)](#contributing)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](#license)

**Sync Your Ear Pods** is a 100% open-source, community-driven multi-headphone and Bluetooth audio router built with **Tauri v2**, **React + TypeScript + Zustand**, and **Rust**.

Anyone is welcome to use, modify, and contribute to this project!

---

## Features
- **Multi-Output Routing (`N` devices)**: Play system audio simultaneously on multiple Bluetooth headphones, wired headsets, and speakers.
- **Per-Output Delay & Auto-Sync**: `0–500 ms` delay slider + numeric input per output to align Bluetooth latency drift, plus an **Auto-sync** click test.
- **Per-Output EQ, Channel Mode & Soft Limiter**: Bass/Treble tone controls, Stereo/Mono/Left/Right channel routing, and soft-clipping limiter up to `150%` volume.
- **Live Meters & Health**: Per-output RMS meters, latency readout, queue fill %, and underrun/overrun counters.
- **Presets, Tray & Hotkeys**: Save/load `Gaming`, `Party`, `Night` presets, system tray menu, `Ctrl+Shift+M` global mute hotkey, and compact Mini Mode.

---

## Tech Stack
- **Frontend**: React 18, TypeScript, Vite, Zustand, Lucide React
- **Backend / Audio Engine**: Rust, Tauri v2, `cpal` / WASAPI

---

## Local Development

### Prerequisites
- [Node.js](https://nodejs.org/) (v18+ recommended)
- [Rust & Cargo](https://www.rust-lang.org/tools/install)
- [Tauri v2 System Dependencies](https://v2.tauri.app/start/prerequisites/) for your OS

### Setup & Run
```powershell
# 1. Clone the repository
git clone https://github.com/<your-username>/sync-your-ear-pods.git
cd sync-your-ear-pods

# 2. Install dependencies
npm install

# 3. Start the app in development mode
npm run tauri dev
```

### Build for Production
```powershell
npm run tauri build
```

---

## Platform Notes
- **Windows**: Uses native WASAPI loopback capture & multi-worker render streams.
- **macOS**: Uses CoreAudio (`cpal`). Install [BlackHole 2ch](https://existential.audio/blackhole/) to capture system audio as a source.
- **Linux**: Uses ALSA/PulseAudio/PipeWire (`cpal`) and auto-selects `.monitor` sources when available.

---

## Contributing
Contributions of all kinds are welcome—bug fixes, new features, UI improvements, documentation, and testing! First-time open-source contributors are especially encouraged to jump in.

1. **Fork** the repository.
2. **Create a branch** for your change:
   ```bash
   git checkout -b feature/your-feature-name
   ```
3. **Make your changes** and test them locally with `npm run tauri dev`.
4. **Commit** your work with a clear message:
   ```bash
   git commit -m "Add: brief description of your change"
   ```
5. **Push** to your fork and **open a Pull Request**.

If you find a bug or have an idea, feel free to open an **Issue** to discuss it first.

---

## Security & Checksums
Unsigned installers will trigger **Windows SmartScreen** (*"Unknown publisher"*) or **macOS Gatekeeper** on first launch. Verify downloads against `SHA256SUMS.txt` attached to each GitHub Release:
```powershell
Get-FileHash .\SyncYourEarPods_*.exe -Algorithm SHA256
```

---

## License
This project is fully open source under the **MIT License**. You are free to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the software.
