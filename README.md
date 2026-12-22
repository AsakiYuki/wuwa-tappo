<div align="center">

<img src="assets/appicon.png" width="128" alt="Wuwa Tappo icon" />

# 🐾 Wuwa Tappo

**A native, cross-platform rebuild of the Wuthering Waves desktop pet, with Linux as a first-class target.**

A floating pet that taps along with every key you press, a keyboard that lights up as you type,
chests to open, outfits to collect.

[![Release](https://img.shields.io/github/v/release/AsakiYuki/wuwa-tappo?style=for-the-badge&color=ffd26f&logo=github)](https://github.com/AsakiYuki/wuwa-tappo/releases/latest)
[![License: GPL-2.0](https://img.shields.io/badge/license-GPL--2.0-a78bfa?style=for-the-badge)](LICENSE)

![Windows](https://img.shields.io/badge/Windows-0078D6?style=flat-square&logo=windows&logoColor=white)
![macOS](https://img.shields.io/badge/macOS-000000?style=flat-square&logo=apple&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-FCC624?style=flat-square&logo=linux&logoColor=black)
![NixOS](https://img.shields.io/badge/NixOS-5277C3?style=flat-square&logo=nixos&logoColor=white)
![Tauri](https://img.shields.io/badge/Tauri_2-24C8DB?style=flat-square&logo=tauri&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-000000?style=flat-square&logo=rust&logoColor=white)
![Vue](https://img.shields.io/badge/Vue_3-4FC08D?style=flat-square&logo=vuedotjs&logoColor=white)
![TypeScript](https://img.shields.io/badge/TypeScript-3178C6?style=flat-square&logo=typescript&logoColor=white)

<img src="docs/images/preview/typing.png" width="420" alt="The pet tapping along while Q and P are pressed" />

</div>

---

## 🔬 What this is

The official Wuwa Tappo ships for Windows and macOS, with no Linux build; Linux players have had to run
the Windows client through Wine or Proton. The client this project was reverse engineered from is the
Windows build `WuwaTappo-global_1.0.5_x64-setup.exe`. This project is a reimplementation in Rust (Tauri 2) and TypeScript, built **after reverse engineering that
client with REA**: its behaviour, item catalog and server routes were recovered from the shipped binary
and frontend. Characters, accessories and emotes are Kuro Games' assets and are **not included**: you download
them inside the app (see [Game images](#game-images)).

**For Linux users this means the pet runs natively.** There is no Wine or Proton layer, and no
compatibility prefix to set up. It is a normal Linux program with the same feature set as the Windows
build, wired into the desktop the way a Linux app should be:

- 🐧 **Native input.** X11 works as is. On Wayland the pet reads `/dev/input` through evdev, which is
  also how Linux controllers are read.
- 🪟 **Native windowing.** wlr-layer-shell on KDE Plasma, Hyprland and Sway; a KWin script for hover-fade
  with passthrough on Plasma 5/6; a StatusNotifierItem tray.
- ❄️ **Nix.** A flake, a NixOS module and an overlay, plus `.AppImage`, `.deb` and `.rpm` packages.

**Added on top of the original:**

- 🎁 **Offline chests.** Unlimited draws with pity tracking and history, no account and no network
  needed. The original's chests are server-side.
- 🐧 **A Linux build**, which the original does not ship.
- 📦 **A smaller download on Windows.** The 1.3.1 installer is about 96 MiB; the official 1.0.6 installer is
  about 193 MiB (202,111,712 bytes).
- 🔒 **Offline by default.** Online mode is opt-in. With it off, the only network access is the one-time
  image download, which starts when you press **Download**.

> [!NOTE]
> The server routes, host and chest prices were read from the decompiled client and have **not** been
> checked against live traffic (see [Online mode](#-online-mode)). The room protocol is documented in
> [docs/room-protocol.md](docs/room-protocol.md), also from static reading only.

## 📸 Preview

<table>
  <tr>
    <td align="center" width="50%"><img src="docs/images/preview/collection.png" alt="Studio: the bag, current outfit and presets" /><br /><sub>🎒 <b>Bag</b>: outfit, emote slots and presets</sub></td>
    <td align="center" width="50%"><img src="docs/images/preview/chests.png" alt="Studio: the results of a ten-chest draw" /><br /><sub>🎁 <b>Chests</b>: ten draws at once</sub></td>
  </tr>
  <tr>
    <td align="center"><img src="docs/images/preview/atlas.png" alt="Studio: the atlas of every item by rarity" /><br /><sub>📖 <b>Atlas</b>: every item, by rarity</sub></td>
    <td align="center"><img src="docs/images/preview/pet.png" alt="The pet playing an emote" /><br /><sub>😆 <b>Emotes</b>: hover the pet, pick one</sub></td>
  </tr>
</table>

## ✨ Features

| | |
| --- | --- |
| 🐱 **Floating pet** | Transparent, always on top, draggable, remembers where you left it |
| ⌨️ **Live keyboard** | Every key, mouse click and controller button taps the pet and lights up its keyboard |
| 🎁 **Chest draws** | Unlimited chests with pity tracking and pull history |
| 👗 **Collection** | Characters, accessories and emotes; preview outfits and save presets |
| ⚗️ **Synthesis** | Trade 5 duplicates for a new item, or 10 for one of the next rarity |
| 😆 **Emotes** | Pick from the emote menu, or press `Ctrl`+`Alt`+`1`…`5` (`Control`+`Option` on macOS) |
| 👻 **Mouse passthrough** | Click straight through the pet; it fades when the cursor is over it |
| 🎮 **Controllers** | XInput & DualSense HID on Windows, IOKit on macOS, evdev on Linux |
| 🖥️ **Multi-monitor** | Cycle the pet between screens |
| 🌐 **Online mode** | Optional: log in with your UID to spend clicks on server chests and redeem codes (off by default) |

## 📥 Download

Grab the package for your system from the **[latest release](https://github.com/AsakiYuki/wuwa-tappo/releases/latest)**:

| OS | Package |
| --- | --- |
| 🪟 Windows 10/11 | `wuwa-tappo-<version>-x64-setup.exe` |
| 🍎 macOS 10.15+ | `wuwa-tappo-<version>-arm64.dmg` (Apple Silicon) · `-x64.dmg` (Intel) |
| 🐧 Linux | `.AppImage` · `.deb` · `.rpm` |
| ❄️ NixOS | `nix run github:AsakiYuki/wuwa-tappo` (see [NixOS](#nixos)) |

> [!NOTE]
> **macOS:** the app is not notarized. The first time, right-click it and choose **Open**, or run
> `xattr -cr "/Applications/Wuwa Tappo.app"`.

<a id="game-images"></a>

## 🖼️ Game images

Characters, accessories and emotes belong to Kuro Games, so neither this repository nor the packages contain
them. On first launch the studio offers to download them from Kuro Games' server (about 110 MB). It is needed
only once; afterwards the app works offline. If you skip it, the pet has no picture until you download them, and
the studio asks again the next time it opens. An app update that brings new items asks for just those.

They are kept in `~/.local/share/wuwa-tappo/assets` (Linux), `%LOCALAPPDATA%\wuwa-tappo\assets` (Windows) or
`~/Library/Application Support/wuwa-tappo/assets` (macOS). Delete the folder to remove them.

## 🔐 Permissions

The pet reacts to keys typed into *any* window, so it needs to see global input:

- 🪟 **Windows:** nothing to set up.
- 🍎 **macOS:** allow **Input Monitoring** (System Settings → Privacy & Security → Input Monitoring).
  macOS asks on first launch; while it's missing, the tray menu has a shortcut to that page.
  Restart the app after granting it.
- 🐧 **Linux (X11):** nothing to set up.
- 🐧 **Linux (Wayland):** Wayland hides other windows' key presses, so the pet reads
  `/dev/input/event*` directly. Use the tray's **⚡ Fix Input Permissions** (until reboot) or
  `./fix-permissions.sh`, which can also install
  [`70-wuwa-tappo-input.rules`](packaging/linux/70-wuwa-tappo-input.rules) permanently.

> [!WARNING]
> On Linux, read access to `/dev/input` lets **every** program you run read raw keystrokes, not
> only Wuwa Tappo. Weigh that before enabling it.

## 🐧 Linux notes

- 🪟 **Native Wayland:** where the compositor supports wlr-layer-shell (KDE Plasma, Hyprland,
  Sway, …) the pet stays above windows and out of the taskbar. On GNOME it is a normal window.
- 🔷 **KDE Plasma 5/6:** hover-fade with passthrough works through a small KWin script.
- 👣 **GNOME:** the tray icon needs the *AppIndicator and KStatusNotifierItem Support* extension.

<a id="nixos"></a>

## ❄️ NixOS / Nix

Run it without installing:

```bash
nix run github:AsakiYuki/wuwa-tappo
```

Or install it system-wide with the NixOS module:

```nix
# flake.nix
{
  inputs.wuwa-tappo.url = "github:AsakiYuki/wuwa-tappo";

  outputs = { nixpkgs, wuwa-tappo, ... }: {
    nixosConfigurations.my-host = nixpkgs.lib.nixosSystem {
      modules = [
        wuwa-tappo.nixosModules.default
        {
          programs.wuwa-tappo.enable = true;
          # Global input on Wayland (see the warning above):
          programs.wuwa-tappo.inputAccess = true;
        }
      ];
    };
  };
}
```

For Home Manager or a plain profile, add `wuwa-tappo.overlays.default` and install
`pkgs.wuwa-tappo`, or use `wuwa-tappo.packages.${system}.default` directly.

## 🌐 Online mode

Everything above works offline, and offline stays the default. **Settings → General → Online Mode**
adds an *Online* tab that talks to the Kuro Games Wuwa Tappo server: UID login (a confirmation code
arrives in the game) or Kuro account login in the browser (the page returns through a `wuwa-buddy://` link), chests paid with clicks, redeem codes and rooms. Turning it off removes the
tab and stops all network access; your `collection.json` is never changed by online mode, and an
imported save cannot switch it on.

- The login token lives in `online.json` next to the save (not inside it, so Export Data never
  includes it). Pages never see it.
- Taps made while logged in are counted as clicks the server has not seen yet; they are reported when
  you log out.
- The routes, the host and the chest prices were taken from a decompiled client and have **not**
  been checked against live traffic. To check them, start the app with `WUWA_TAPPO_ONLINE_SAMPLES=1`:
  each server reply is then saved to `online-samples/` in the save folder (login replies are
  skipped). Samples contain account data, so look before sharing one.
- Online mode syncs the account's bag, desktop chests (`left`/`right`), appearance, presets (including in-place updates), favorites, server synthesis (5 duplicates for the same rarity, 10 for the next one) and the realtime room socket ([docs/room-protocol.md](docs/room-protocol.md)). While online mode is on, local synthesis and chest draws are disabled and the server does them instead. The synthesis reply format has not been checked against live traffic.

## 🛠️ Development

**You need:** [Node.js](https://nodejs.org) 18+ (or [Bun](https://bun.sh)) and
[Rust](https://rustup.rs).

<details>
<summary>📦 Per-OS build dependencies</summary>

- 🪟 **Windows:** the MSVC C++ build tools, or the GNU toolchain with MinGW
  (`rustup toolchain install stable-x86_64-pc-windows-gnu` and `scoop install mingw`);
  `bun start` picks whichever is installed.
- 🍎 **macOS:** the Xcode command line tools (`xcode-select --install`).
- 🐧 **Linux:** `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libx11-dev libxtst-dev libxi-dev libgtk-layer-shell-dev`
- ❄️ **NixOS:** nothing. `bun start` enters `shell.nix` on its own, which has Rust and every library.

</details>

```bash
npm install
npm start          # or: bun start
```

`npm start` builds the renderer and runs the app on every OS.

| Command | What it does |
| --- | --- |
| `npm start` | ▶️ Run the app |
| `npm start -- --x11` | 🐧 Run through XWayland instead of native Wayland |
| `npm test` | 🧪 Test the game logic |
| `npm run build` | 📦 Package the app for this OS |
| `npm run assets:sync` | 🖼️ Update the item catalog and image addresses from the game's server |

> [!TIP]
> During development, macOS asks for Input Monitoring for your **terminal**, not for the app.

### 🚀 Releasing

Bump `version` in `package.json`, then push a matching tag:

```bash
git tag v<version> && git push origin v<version>
```

The **Release** workflow builds Windows, Linux and macOS (arm64 + x64) and puts every package on one
GitHub release.

## 🧩 How it fits together

```text
src/
├── renderer/     🎨 Vue 3 pages: the pet and the studio
├── domain/       🎲 Game logic: draws, pity, synthesis, presets
├── backend/      🔌 Entry point the app runs the game logic through
└── native/       🎮 Controller watchers (XInput, IOKit)
src-tauri/        🦀 The Tauri app: windows, input, tray, saving
assets/           🖼️ Item catalog, interface images, icons
```

The game logic is TypeScript, bundled into one script that the Rust side runs in QuickJS. Your
collection is saved in `collection.json`. More in [src-tauri/README.md](src-tauri/README.md).

## 📜 License

Wuwa Tappo is licensed under the [GNU General Public License v2.0 only](LICENSE) (`GPL-2.0-only`),
the same license as the Linux kernel. Copyright (C) 2026 Nguyễn Văn Trọng (Asaki Yuki).

This project started as a fork of [Wuwa-Tappo-Offline-Edition](https://github.com/JoenardoQ/Wuwa-Tappo-Offline-Edition)
and has since been refactored into fully readable, structured source code. The code it was forked from is
Copyright (c) 2026 Qiao, Yanning and is under the MIT License, kept unchanged in [LICENSE-MIT](LICENSE-MIT);
that notice still applies to any of the original code. The fork and all changes made in it are distributed
under GPL-2.0-only. See [NOTICE](NOTICE). 💛
