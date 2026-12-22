# The app

Wuwa Tappo on Tauri v2 (system WebView): the desktop pet and the studio (collection, atlas, synthesis,
chests, presets, settings). The Vue pages (`src/renderer`) talk to the Rust side through
`window.petAPI`, which `bridge.js` provides on Tauri's IPC.

**Game logic** is TypeScript (`src/domain`: draws, pity, synthesis, equipping, presets and tap
counting), bundled by `vite.backend.mts` into `frontend/backend.js` and run in QuickJS
(`src/backend.rs`).

**Save.** `collection.json` in the OS config directory, written through a temp file, `.bak` and rename;
a corrupt save is copied aside. A second launch just brings the running app's studio forward.

Covered: transparent frameless always-on-top pet off the taskbar, click-through with cursor
forwarding (hover-fade), dragging (position is saved), the studio window (frameless: drag, resize
edges, maximize, zoom; closing it destroys it, which frees its web process and decoded images),
import/export dialogs, the tray menu (collection, show/reset pet, mouse passthrough, input
on/off, pressed keys on/off, Linux input-permission fix, exit; a click on the icon opens the studio,
on Linux through a StatusNotifierItem), global keyboard/mouse input (rdev; on Linux also evdev, which works on Wayland; on macOS a CGEventTap), Ctrl/Meta+Alt+1…5 emote shortcuts, and
controllers (XInput watcher on Windows, evdev on Linux, IOKit watcher on macOS).

Launch at startup (`autostart.rs`) registers the app for the current user only: a value under
`HKCU\…\CurrentVersion\Run` on Windows, a LaunchAgent in `~/Library/LaunchAgents` on macOS, and an XDG
autostart entry in `~/.config/autostart` on Linux (an AppImage registers the image itself; on Nix it is
the installed profile's path, so updates keep working, and a build run from source on NixOS cannot be registered). Turning the setting off, or resetting the data,
removes the entry.

**Game images** (`app/assets.rs`) are not shipped. When the user presses Download in the studio, the images in
`asset-manifest.json` are fetched from Kuro Games' CDN into the local data directory, thumbnails are shrunk and
`body4.png` (both hands down) is composed from the game's three poses. Pages load them through the
`wuwa-asset:` protocol, which only reads that folder and only for keys in the manifest.

**Online mode** (`online/`) is the only other network access, and only while the `onlineMode` setting is on:
`petAPI.online.request(method, endpoint, body)` accepts a fixed list of routes, adds the stored login
token (`online.json`, mode 0600 on Unix) and returns only the reply's data, never the token. The
studio's `src/renderer/studio/online/` validates every reply (`src/domain/online.ts`) and rejects what
it does not recognise.

## Run

`bun start` (or `npm start`) builds and runs it on Windows, Linux and macOS;
`bun run build` packages it.

Windows needs either the MSVC C++ build tools, or the GNU toolchain with MinGW
(`rustup toolchain install stable-x86_64-pc-windows-gnu` and `scoop install mingw`); `start.cjs`
picks whichever is installed.

Linux needs `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libx11-dev libxtst-dev libxi-dev libgtk-layer-shell-dev`.
On Wayland sessions it runs as a native Wayland client. Where the compositor supports wlr-layer-shell
(KDE Plasma, Hyprland, Sway, …) the pet is a layer surface: anchored to a screen corner, moved by
dragging, above windows when "always on top" is on, and never in the taskbar. Elsewhere (GNOME) it is
a normal window, which Wayland does not let the app place. `bun start -- --x11` runs it through XWayland
instead; `WUWA_TAPPO_LAYER_SHELL=0` keeps the pet a normal window on Wayland.
Hover-fade with mouse passthrough needs the global cursor position, which Wayland hides from apps:
on KDE Plasma a small KWin script sends it over D-Bus; other Wayland compositors have no fade while
passthrough is on. NixOS needs nothing installed:
`bun start` / `bun start:nix` enter `shell.nix`, which has the Rust toolchain and these libraries.
macOS (10.15+) needs only the Xcode command line tools. Global input needs the **Input Monitoring**
permission (System Settings > Privacy & Security > Input Monitoring; macOS asks on first launch, and
the tray offers a shortcut while it is missing); restart the app after granting it. During
development the permission belongs to the terminal that runs `bun start`. The .app bundle carries
`mac-gamepad-watcher` next to the executable (`tauri.macos.conf.json`).

Releases: push a `v<version>` tag matching package.json and the `Release` workflow builds Windows
(NSIS), Linux (deb, rpm, AppImage) and macOS arm64/x64 (dmg, zip) packages onto one GitHub release.
The macOS app is only ad-hoc signed, so a downloaded copy needs `xattr -cr "/Applications/Wuwa Tappo.app"`
(or right-click > Open) on first launch.
