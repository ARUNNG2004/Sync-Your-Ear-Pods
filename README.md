# SyncAll

[![Open Source](https://img.shields.io/badge/Open%20Source-100%25-brightgreen.svg)](https://opensource.org/)
[![Contributions Welcome](https://img.shields.io/badge/Contributions-Welcome-blue.svg)](#contributing)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](#license)

**Play the sound of one computer or phone on several headphones and speakers at the same time.**

SyncAll copies whatever your device is playing to every output you choose: Bluetooth headphones, wired headsets, USB audio and speakers. Each output has its own volume, delay and tone. It is free, open source, and runs on Windows, Android, macOS and Linux.

![The router page with three outputs playing](docs/images/router.png)

## Contents

- [Features](#features)
- [What works on each system](#what-works-on-each-system)
- [Install](#install)
- [Quick start](#quick-start)
- [Using the app](#using-the-app)
- [Getting everything in sync](#getting-everything-in-sync)
- [Limits](#limits)
- [Troubleshooting](#troubleshooting)
- [Privacy and permissions](#privacy-and-permissions)
- [How it works](#how-it-works)
- [Development](#development)
- [Releases](#releases)
- [Contributing](#contributing)
- [License](#license)

## Features

- **Many outputs at once.** Add as many outputs as you like; the app sets no limit.
- **Bluetooth inside the app.** Find and pair headphones without opening the system settings (Windows and Android).
- **Each device listed once.** Windows describes one headset several times (stereo, hands-free, microphone). SyncAll shows the one device you own and whether it is really connected.
- **Separate controls for each output.** Volume up to 150%, mute, 0–500 ms delay, bass, treble, and stereo, mono, left-only or right-only sound.
- **Safe loudness.** A soft limiter reduces harsh distortion when you go above 100%.
- **Live meters.** Level, latency and queue readings for each output (Windows and Android).
- **Presets.** Three buttons that load a saved set of outputs and master volume.
- **Desktop extras.** A global mute hotkey, a tray menu and a small always-on-top mini mode.

## What works on each system

| | Windows | Android 10+ | macOS | Linux |
| --- | --- | --- | --- | --- |
| Play on several outputs | Yes | Yes, with one Bluetooth headset at a time | Yes | Limited, see [Linux](#linux) |
| Capture system sound | Built in | Built in, asks each time you start | Needs [BlackHole](https://existential.audio/blackhole/) | Needs a "monitor" source |
| Find and pair Bluetooth devices | In the app | In the app | System settings | System settings |
| Connect or disconnect a paired headset | In the app | System settings | System settings | System settings |
| Forget a paired device | In the app | In the app, unless the phone refuses | System settings | System settings |
| Meters for each output | Yes | Yes | No | No |
| Buffer setting | Yes | Yes | No effect | No effect |
| Tray menu, hotkey, mini mode | Yes | No | Yes | Yes, but the hotkey needs X11, not Wayland |

> [!NOTE]
> Windows is the main platform. Android support is new and has been tested on an Android 14 emulator, and Linux support is experimental. Reports from real phones, Macs and Linux computers are very welcome. The Android app installs on Android 7 and newer, but routing needs Android 10.

## Install

Download the file for your system from the [Releases page](https://github.com/ARUNNG2004/Sync-Your-Ear-Pods/releases).

| System | File |
| --- | --- |
| Windows | `.exe` or `.msi` |
| macOS | `.dmg`: `aarch64` for Apple silicon, `x64` for Intel |
| Linux | `.deb`, `.rpm` or `.AppImage` |
| Android | `SyncAll_<version>_android.apk` |

The installers are not signed by a paid certificate, so your system may warn you the first time. Only continue with files from the Releases page above.

- **Windows:** in the SmartScreen window, choose **More info**, then **Run anyway**.
- **macOS:** move SyncAll to **Applications** and open it once. Then go to **System Settings → Privacy & Security** and press **Open Anyway**. If macOS says the app is damaged, which is common for unsigned apps on Apple silicon, run `xattr -dr com.apple.quarantine /Applications/SyncAll.app` in Terminal and open it again.
- **Android:** allow your browser or file manager to install apps when asked. If an update will not install, uninstall the old version first.

## Quick start

The four pages open from the icons on the left, or at the bottom on a phone: arrows for **Audio Router**, the Bluetooth sign for **Bluetooth & Audio Devices**, a pulse line for **Latency & Health** and a gear for **Settings**.

### Windows

1. Open the **Bluetooth & Audio Devices** page. Headsets that are already paired with this PC are in the list: press **Connect** or **Add to router** next to each one.
2. For a new headset, press **Add Bluetooth device** and put the headset in pairing mode (usually: hold its button until the light blinks). Press **Pair** when it appears. A device that connects is added to the router, the list of outputs on the **Audio Router** page, for you.
3. Open the **Audio Router** page. Leave **SOURCE** on **System default**, so SyncAll always copies from the device Windows is playing on.
4. Press **Add External** to add any wired or USB devices as well.
5. Press **Start Routing** and play something. On a new installation routing starts by itself when the app opens, and begins as soon as a second device is connected.

### Android

1. Open the **Bluetooth & Audio Devices** page. On Android 12 and newer, press **Allow** so the app can see Bluetooth devices.
2. Press **Add Bluetooth device** to pair a new headset. On Android 10 and 11, turn on Location first and allow it when asked. If the headset is paired but not connected, press **Connect in settings** next to it instead.
3. Press **Add to router** next to each output you want, for example your headset and the phone speaker.
4. On the **Audio Router** page, press **Start Routing** and accept the prompts. [Why it asks](#android-permissions).
5. Play something in another app. Routing continues in the background; stop it in the app or from the notification.

<img src="docs/images/phone.png" alt="SyncAll on a phone, routing to headphones and the phone speaker" width="280">

### macOS

1. Install [BlackHole 2ch](https://existential.audio/blackhole/), a free virtual sound device. SyncAll needs it to capture the Mac's sound.
2. Connect your headphones in the system's Bluetooth settings.
3. Choose BlackHole as the Mac's sound output. Do this last, because macOS often switches to headphones when they connect.
4. In SyncAll, choose BlackHole as the **SOURCE**, add your outputs and press **Start Routing**. If macOS asks for microphone access, allow it: macOS treats BlackHole as a microphone.
5. When you are done, change the Mac's sound output back, or you will hear nothing.

### Linux

SyncAll uses ALSA on Linux. ALSA usually lists sound cards and general entries such as `pulse` or `pipewire`, but not each Bluetooth headset by name, so you connect the parts with `pavucontrol`. Each entry can be used only once, either as the **SOURCE** or for one output, which limits how many headsets you can reach.

1. Connect your headphones in the system's Bluetooth settings.
2. In SyncAll, choose a **SOURCE** with "monitor" in its name. If there is none, turn the master volume down for now, because SyncAll will first pick up the default input, which can be your microphone.
3. Press **Add Output** and choose a wired or USB device, or `pulse` or `pipewire` for a Bluetooth headset. Press **Start Routing**.
4. In the **Playback** tab of `pavucontrol`, find the entry with `sync-your-ear-pods` in its name, which is SyncAll, and send it to your headset.
5. If you had no monitor source, open the **Recording** tab and point the `sync-your-ear-pods` entry to the monitor of the device your apps play on. Do not also use that device as an output, or you will get an echo.

## Using the app

### Audio Router

**SOURCE** is the sound that gets copied. On Windows, **System default** follows the device Windows plays on, also when that changes because a headset connects. Choose a device by name only if your apps play on one that is not the default. On Android it is always the phone's own sound. On macOS and Linux the list shows input devices, including your microphone, so choose BlackHole or a monitor source.

Each row under **OUTPUTS** is one device:

| Control | What it does |
| --- | --- |
| Checkbox | Turns the output on or off |
| Device list | Chooses the device |
| **Vol** | 0–150% |
| **Delay** | 0–500 ms, by slider or number |
| Speaker button | Mutes this output |
| Sliders button | Opens **Bass** and **Treble** (−12 to +12 dB) and **Channels** (Stereo, Mono Mix, Left Only, Right Only) |
| **Test** | Plays two short notes on that device |
| Bin button | Removes the output. Stop routing first. |

Volume, mute, delay, tone and channel changes apply immediately. While routing is on, press **Refresh** after you:

- add an output, choose another device for one, or turn on one that was off when routing started
- load a preset
- reconnect a headset that dropped out (Windows and Android do this by themselves)

Each row also shows a status:

| Status | Meaning |
| --- | --- |
| Choose... | You have not chosen a device for this row yet |
| Ready | The device is connected and will play when you start routing |
| Playing | SyncAll is sending sound to this device |
| Direct | Your system already plays here by itself, so SyncAll sends no second copy. Use the system volume; this row's controls have no effect. |
| Muted / Disabled | You turned the sound or the output off |
| Offline | The device was not connected when you looked or started routing |
| Duplicate | The same device is already used in another row |
| Stream error, Open failed or similar | The device dropped out or could not be opened. Reconnect it and press **Refresh**. |

On macOS and Linux a row keeps showing **Playing** while routing is on, even after you mute it, turn it off or the device drops out. If a device goes silent there, reconnect it and press **Refresh**.

A **HFP Low Quality** badge means only the headset's call output is available. See [Troubleshooting](#troubleshooting).

Other buttons on this page:

- **Add Output** adds an empty row, in which you choose one device.
- **Add External** adds every connected device except built-in speakers and virtual devices. You can include those in Settings. SyncAll recognises them by name, which works best on Windows. TVs and monitors connected by HDMI or DisplayPort often count as built-in, so add them with **Add Output**. On macOS and Linux it may add rows you do not want.
- **Auto-sync** plays the test notes on all your outputs at once. See [Getting everything in sync](#getting-everything-in-sync).
- **Gaming, Party, Night** are presets. Click to load one. **Shift+click** saves your current outputs and master volume to it, so saving needs a keyboard. Until you save something, they only change the master volume (100%, 120% and 65%).

### Bluetooth & Audio Devices

![The devices page while searching for new Bluetooth devices](docs/images/devices.png)

This page lists your paired, plugged-in and built-in devices. On Linux it lists Bluetooth devices only. Virtual devices are hidden unless you turn them on in Settings.

| Status | Meaning |
| --- | --- |
| Connected | Ready to use |
| Connected, audio not ready | The headset is connected but has not started its audio output |
| Connected, no audio output | Connected, but it cannot play sound for you, such as a phone |
| Paired, not connected | Known to your system, but switched off, out of range or used by another device |

If a device needs a code, Windows users see it in the app and Android users see the phone's own prompt. The bin button forgets a paired device after asking you to confirm.

### Latency & Health

These readings are available on Windows and Android.

| Column | Meaning |
| --- | --- |
| Latency | The app's own buffer plus your delay. The extra time a Bluetooth headset needs is not included, because the app cannot measure it. |
| Queue fill | How much sound is waiting to be played |
| Underruns | Times the app looked for new sound and found none. On Windows this also rises during normal playback, so a rising number alone is not a fault. |
| Overruns | Times sound was skipped because the output could not keep up |

Judge by ear. If you hear gaps or crackling, or overruns keep climbing, try the **Stable** buffer.

### Settings

| Setting | Options |
| --- | --- |
| Theme and accent colour | Dark, light or system, plus any colour |
| Buffer preset | Low latency (15 ms), Balanced (30 ms, default), Stable (60 ms). Applies the next time routing starts. |
| Include internal laptop speakers | Lets **Add External** add built-in speakers |
| Include virtual audio utilities | Shows virtual devices such as VB-Cable and lets **Add External** add them |
| Set up automatically (Windows; on by default for new installations) | When the app opens, connects the saved headsets, adds connected devices to the router and starts routing. Devices that connect later join too. To keep a device out, untick its row instead of deleting it. |
| Auto-start routing on launch (other systems) | Starts routing when the app opens |
| Copy Diagnostics | Copies the version, system, device counts, settings path and a short log for a bug report |

### Desktop extras

- **Ctrl+Shift+M** (**Cmd+Shift+M** on macOS) mutes or unmutes everything SyncAll plays, even when another app is in front. On Linux this needs an X11 session. The keys cannot be changed yet, and nothing happens if another program already uses them.
- **Tray menu:** show the window, start or stop routing, quit.
- **Mini mode:** the button next to the master volume shrinks the window and keeps it on top.
- Closing the window quits the app and stops routing. Minimise it to keep listening.
- On Windows, closing also disconnects the Bluetooth headsets that SyncAll connected, so Windows goes back to its earlier sound output. Headsets that were connected before you opened the app stay connected, and all of them stay paired.

## Getting everything in sync

Every Bluetooth headset adds its own delay, often 100–300 ms, and two models rarely match. SyncAll cannot measure this, so you set it by ear:

1. Stop routing if it is on. On Windows, make a device that is not one of the headsets, such as the laptop speakers, the Windows sound output. **Sound Settings** on the devices page takes you there. Then leave **SOURCE** in SyncAll on **System default**. When you start routing, every headset is a copy with its own **Delay**. A row marked **Direct** cannot be delayed.
2. Start routing and play something with a clear beat.
3. Listen to two devices together. Raise the **Delay** of the one you hear **first** until they match.
4. Repeat for the others, always comparing with the slowest device, which stays at 0 ms.

On Android you cannot choose the source. The device the phone is using is always **Direct**, and you can only delay the others.

**Auto-sync** plays the same notes on every connected output that is turned on, which quickly shows how far apart they are. Stop routing first, so the notes are not copied as well. It does not change any setting, and it ignores the delays you have set, so check your result with real music. Do not rely on it on Android, where devices may start the notes at different times.

For video, remember that every copy is later than the picture. Many players have their own audio delay setting to correct this.

## Limits

- **Bluetooth headsets on one computer:** the app sets no limit, but all headsets share one Bluetooth adapter. Bluetooth allows up to 7 connections per adapter, and many adapters stutter when more than 2 or 3 headsets play at once.
- **Bluetooth headsets on Android:** Android normally plays to one at a time. You can add wired or USB headphones or the phone speaker. Not every phone can play on every pair, and the row shows an error if yours cannot.
- **Protected apps on Android:** an app can block its sound from being captured. You will hear it only on the phone's own output.
- **Not for calls:** the delay is fine for music and films but noticeable in calls and fast games.

### Known issues

- **Tray menu:** the tray entry has no picture yet. On Windows, look for an empty space with the tooltip "SyncAll". **Show SyncAll** does not bring back a minimised window; use the taskbar or Dock.
- **Status after routing ends by itself:** if you stop from the Android notification, or the source fails, rows can still say **Playing** or **Direct**. The bar at the bottom shows the truth: **Live** or **Stopped**.
- **macOS and Linux, mute:** an output that was muted or turned off can come back up to a second late. Press **Refresh** to fix it.
- **macOS and Linux, Connect in settings:** this button shows an error. Open the system's Bluetooth settings yourself.
- **macOS, microphone access:** macOS may block the captured sound without asking. Check **System Settings → Privacy & Security → Microphone** if the level bar stays empty.

## Troubleshooting

| Problem | What to try |
| --- | --- |
| A headset does not show up in the search | If it is already paired, it is not in the search but in the list below it: press **Connect** there. Otherwise put it in pairing mode, not just switched on, disconnect it from other phones and computers, and press **Search again**. Only headphones, speakers and TVs are shown at first; press **Show … non-audio** to see the rest. |
| "… did not answer" when connecting | Switch it on or take it out of its case, and disconnect it from the phone it last used. |
| "Windows has no audio driver ready" | Forget the device with the bin button, then pair it again. |
| "Your sound already plays there" | The only output is also the source. Add another output, or choose a different source. |
| The level bar under **SOURCE** stays empty while music plays | The **SOURCE** is not the device your apps play on. On Windows, press **Use Default**. On macOS, choose BlackHole both here and as the Mac's sound output. On Linux, choose a monitor source. |
| Only one headset plays, though all rows say **Playing** (Windows) | Windows plays directly on that headset, while SyncAll copies from another, silent device. Set **SOURCE** to **System default**. |
| Sound stutters | Use the **Stable** buffer (Windows and Android), play on fewer Bluetooth headsets, and keep them close to the computer. |
| **HFP Low Quality** badge | Windows offers only the headset's call output, not its stereo output. Disconnect the headset and connect it again, or turn on its stereo output in the Windows sound settings, then press **Refresh**. |
| Music sounds like a phone call | An app is using the headset's microphone, which switches it to call mode. Close that app, or choose another microphone in it. |
| "This phone can't play here and on its current device at the same time" | A limit of that phone. Try another pair of outputs, such as a Bluetooth headset with the speaker. |
| Silence from one Android app | That app may block capturing. Try another app to check. |
| Android says the app is not installed | Uninstall the old version, then install the new file. |

Still stuck? Open an [issue](https://github.com/ARUNNG2004/Sync-Your-Ear-Pods/issues) with your system, your headset models and the text from **Settings → Copy Diagnostics**. Check that text before you post it: the settings path can include your user name, and the log can include a device name or the Bluetooth address of your headset.

## Privacy and permissions

- Sound is processed in memory on your device. It is never saved or sent anywhere.
- On macOS and Linux SyncAll records the input you choose as **SOURCE**. If you choose a microphone, it plays your microphone.
- There are no accounts, ads or tracking.
- The only thing the app itself loads from the internet is its fonts, from Google Fonts. Without a connection it uses your system's fonts.

Settings are kept in one file, `sync_your_ear_pods_config.json`:

| System | Folder |
| --- | --- |
| Windows | `%APPDATA%\com.syncall.app` |
| macOS | `~/Library/Application Support/com.syncall.app` |
| Linux | `~/.config/com.syncall.app` |
| Android | The app's private storage |

To reset the app, close it and delete that file. On Android, clear the app's storage instead.

### Android permissions

| Prompt | Why |
| --- | --- |
| Nearby devices (Android 12+) or Location (Android 11 and older) | To find and pair Bluetooth devices. Older Android versions require Location for this; SyncAll does not use your position. |
| Record audio | Android requires it for copying sound from other apps. SyncAll does not listen to the microphone. |
| Screen recording or casting, on every start | Android offers sound capture only through this prompt. SyncAll uses the sound and does not capture the picture. |
| Notifications (Android 13+, optional) | Shows that routing is on, with a **Stop** button |

## How it works

```mermaid
flowchart LR
  apps[Your apps] --> source[Source device]
  source --> capture[Capture]
  capture --> q1[Queue 1] --> p1[Delay, tone, channels, volume, limiter] --> o1[Headset 1]
  capture --> q2[Queue 2] --> p2[Delay, tone, channels, volume, limiter] --> o2[Headset 2]
  capture --> q3[Queue N] --> p3[Delay, tone, channels, volume, limiter] --> o3[Speaker N]
```

One thread captures the source. Each output has its own queue and its own thread, so a slow headset does not hold up the others.

- **Different clocks:** no two devices run at exactly the same speed. On Windows, when an output falls more than 250 ms behind, SyncAll skips ahead so the delay cannot keep growing.
- **Different sample rates:** on desktop, sound is converted for outputs that do not run at the source's rate.
- **One entry per device (Windows):** all parts of one headset share a container id, which SyncAll uses to join them.
- **No echo (Android):** SyncAll keeps checking which device the phone is using and does not send that device a second copy. Android 10 to 12 do not tell apps which device that is, so there SyncAll assumes Bluetooth first, then wired or USB.

| Part | Windows | macOS and Linux | Android |
| --- | --- | --- | --- |
| Sound | WASAPI loopback and shared mode | `cpal` | `AudioPlaybackCapture` and `AudioTrack` |
| Bluetooth | WinRT and the Bluetooth audio driver | Lists paired devices only | Android Bluetooth API |
| Language | Rust | Rust | Kotlin |

The interface is React 18, TypeScript, Zustand and Vite, inside [Tauri 2](https://v2.tauri.app/).

## Development

### Project structure

```text
src/                         Interface
  App.tsx                    Router, health and settings pages
  components/DevicesView.tsx Bluetooth & Audio Devices page
  store/useAppStore.ts       App state and saved settings
src-tauri/src/               Rust backend
  lib.rs                     Commands, tray menu and hotkey
  audio.rs                   Device list, capture and outputs
  dsp.rs                     Delay, tone, limiter, resampling
  devices.rs                 Joins duplicate entries into one device
  bluetooth/                 Windows, Android, and macOS/Linux versions
  mobile.rs                  Connects Rust to the Android plugin
  config.rs                  Settings file and upgrades from old versions
src-tauri/mobile-plugin/     Android plugin (Kotlin)
.github/workflows/           Release build
```

### Run it on your computer

You need [Node.js](https://nodejs.org/) 18, 20, or 22 and newer, the latest stable [Rust](https://www.rust-lang.org/tools/install), and the [Tauri system packages](https://v2.tauri.app/start/prerequisites/) for your system. On Linux, also install the ALSA development package: `libasound2-dev` on Debian and Ubuntu, `alsa-lib-devel` on Fedora.

```bash
git clone https://github.com/ARUNNG2004/Sync-Your-Ear-Pods.git
cd Sync-Your-Ear-Pods
npm install
npm run tauri dev
```

Quit an installed SyncAll first. Only one copy can run at a time, so the development version would close and the installed one would come to the front.

### Check your changes

```bash
npx tsc --noEmit                                         # types
cargo test --lib --manifest-path src-tauri/Cargo.toml    # Rust tests
```

### Build installers

```bash
npm run tauri build
```

The results are in `src-tauri/target/release/bundle`.

### Build for Android

You need JDK 17, the Android SDK and NDK `26.3.11579264`. Set `ANDROID_HOME` to the SDK folder and `NDK_HOME` to the NDK folder.

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android
npx tauri android init
cp -r src-tauri/icons/android/. src-tauri/gen/android/app/src/main/res/   # app icon
npm run tauri android build -- --apk
```

In Windows PowerShell, copy the icons with this line instead:

```powershell
Copy-Item -Recurse -Force src-tauri/icons/android/* src-tauri/gen/android/app/src/main/res/
```

- `src-tauri/gen/android` is generated, so do not edit or commit it. The Kotlin code is in `src-tauri/mobile-plugin`.
- On Windows, build from a folder **without spaces** in its path. The Android NDK's linker script fails on them.
- To try your changes on a phone, turn on USB debugging, connect it by USB and run `npm run tauri android dev` instead. Uninstall a SyncAll from the Releases page first, because it is signed with a different key.

The build creates an unsigned `.apk` under `src-tauri/gen/android/app/build/outputs/apk`, which Android will not install. To sign it, [create a key](#sign-the-android-app) and use the two tools in the SDK's `build-tools/<version>` folder:

```bash
zipalign -p -f 4 <unsigned.apk> aligned.apk
apksigner sign --ks release.keystore --ks-key-alias syncall --out SyncAll.apk aligned.apk
```

## Releases

> [!IMPORTANT]
> Every push to `main` builds and **publishes** a release straight away. Pushing a `v*` tag or starting the workflow by hand does the same. Work on a branch until your change is ready.

1. Set the same new version in `package.json`, `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`, then run `npm install` to update `package-lock.json`. Always raise the number: with the old one, the files in the existing release are replaced while its tag and source code stay at the old commit.
2. Merge into `main`. You do not need to push a tag, because the release is named after the version in these files. The [workflow](.github/workflows/release.yml) builds Windows, macOS (Apple silicon and Intel), Linux and Android, and attaches the files to the release.

### Sign the Android app

Android accepts an update only if it is signed with the same key as the installed version. Create one key and keep it safe:

```bash
keytool -genkeypair -keystore release.keystore -alias syncall -keyalg RSA -keysize 2048 -validity 10000
base64 -w0 release.keystore   # on macOS: base64 -i release.keystore
```

In Windows PowerShell, use this line instead of `base64`. It copies the value to the clipboard:

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes("$PWD\release.keystore")) | Set-Clipboard
```

Then add two secrets in the GitHub repository settings:

| Secret | Value |
| --- | --- |
| `ANDROID_KEYSTORE_BASE64` | The Base64 text of the key file |
| `ANDROID_KEYSTORE_PASSWORD` | The password you chose |

Without these secrets, each build is signed with a new temporary key, and users must uninstall the app before every update. Never commit the key, and keep a backup: if you lose it, nobody can update without uninstalling.

## Contributing

Bug reports, fixes, translations, documentation and tests on real devices are all welcome, also if this is your first open source contribution. For bigger changes, please open an [issue](https://github.com/ARUNNG2004/Sync-Your-Ear-Pods/issues) first.

1. Fork the repository, clone your fork (use its address in the `git clone` line [above](#run-it-on-your-computer)) and create a branch: `git checkout -b my-change`
2. Make your change and try it with `npm run tauri dev`.
3. Run the [checks](#check-your-changes).
4. Open a pull request that says what changed and which systems and devices you tested.

## License

SyncAll is released under the [MIT License](https://opensource.org/license/mit). You may use, change and share it, including commercially.
