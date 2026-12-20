# Krab's Account Manager

A fast, native Windows app to manage and launch your own Roblox accounts side by side.

> **Made with AI.** This app was designed and written with the help of AI (Claude by Anthropic),
> directed and tested by its owner.
>
> **Built with Rust.** The core is written in [Rust](https://www.rust-lang.org/) with
> [Tauri 2](https://tauri.app/): a small, memory-safe native program, not a browser bundle or a script.

Not affiliated with or endorsed by Roblox Corporation.

## Features

### v2.0

- **Games tab:** watch a specific game, such as Anime Pixel Legends. The app reads the text in the
  Roblox window with Windows' built-in OCR (it only reads the screen, it never touches the game) and
  spots rare drops from a checklist you choose
- Rarity tiers with their own colours and sounds
- Drop screenshots, with a gallery to look back at them
- Drop stats
- Discord alerts, with the drop screenshot attached
- Account search, filter and sort, plus drag to reorder
- Expired-login alerts and a "Log in again" button that keeps your labels
- Playtime stats per account and per game on the History page
- Fixes: closing Roblox with its own X no longer triggers auto-rejoin, mute keeps working during a
  rejoin, the login window closes when the app goes to the tray, and re-adding an account keeps its labels

### v1.2

- Launch presets, session timer and a history of launches, crashes and rejoins
- Mini always-on-top switcher bar to jump between accounts
- Mute and slow down the Roblox windows you're not using (Windows volume and priority only)
- Tray icon, close to tray, start with Windows, adjustable wait between launches
- Password strength check and a themed update progress screen

### v1.1

- Server browser: pick a public server (players, ping) and send accounts there
- Real Roblox avatars for accounts and icons for saved games
- Themes: Obsidian, Crimson, Ocean, Emerald, Gold, plus a darker mode
- Backup export/import of labels and settings (logins are never in the file)

### v1.0

- Save accounts behind one master password and launch many at once
- Dashboard that docks the Roblox windows into the app, with pages and fullscreen
- Same server for all, join a friend by username, private server links
- Account status: online / in game, Robux, expired-login warning
- Groups, notes and colours for accounts
- Auto-rejoin when a client crashes
- Global hotkeys
- Automatic updates from this repository's releases (signed)

See the [update log](CHANGELOG.md) for what changed in every version.

## Good to know

- **Roblox limits the window size.** A Roblox window can't be made smaller than about 800x600, so only
  a few fit on one screen without overlapping (2 side by side on a 1080p screen). The Dashboard shows as
  many as fit and puts the rest on extra pages (‹ 1/2 ›). This is a Roblox limit, not an app setting.
- **New accounts get Roblox security checks.** Roblox may show a security check (like "Press and hold"
  or a puzzle) when you sign in, especially for new accounts or many logins in a short time. You solve
  it yourself in the login window; the app never skips or solves these checks. Launching many accounts
  quickly can also trigger checks, which is why there is a wait between launches.

- **Drop detection needs a visible window.** The Games tab can only read Roblox windows that are
  visible (docked in the Dashboard or open on screen), not minimized ones.

## Safety

What the app does to keep your accounts safe:

- **Your logins never leave your PC** except to Roblox's own servers. There is no account system,
  no telemetry, no analytics and no third-party server.
- **Encrypted on disk.** Saved logins are encrypted with your master password (scrypt + AES via Fernet)
  and Windows DPAPI. The password itself is never stored.
- **Logins stay in the Rust core.** They are never shown in the window, written to logs or put in URLs.
- **You sign in on Roblox's real login page**, in a private window. The app never sees your Roblox password.
- **No cheats, no injection.** The app does not modify, inject into or automate Roblox gameplay. It only
  launches the official Roblox Player the same way the website does.
- **Signed updates.** Every update is signed; the app refuses an update whose signature doesn't match.
- **Open source.** All the code is here to read.

No software is risk-free: keep your master password strong, and only download the installer from this
repository's Releases page.

## Install

Download `Krabs-Account-Manager_x.y.z_x64-setup.exe` from
[Releases](https://github.com/krabdead/krabs-account-manager/releases/latest) and run it.
The app checks for updates on start and asks before installing one.

Windows 10/11 x64. Requires the Roblox Player.

### "Windows protected your PC" (SmartScreen)

When you run the installer, Windows SmartScreen will most likely show a blue
**"Windows protected your PC"** warning. This is expected: the installer is not signed with a paid
Windows code-signing certificate yet, and SmartScreen warns about any new file that few people have
downloaded. It does not mean a virus was found.

To install anyway: click **More info**, then **Run anyway**.

Only do this for the installer downloaded from this repository's
[Releases](https://github.com/krabdead/krabs-account-manager/releases) page. If you're unsure, you can
upload the file to [VirusTotal](https://www.virustotal.com/) first, or build it yourself from source.
Updates installed from inside the app are checked against the app's own update signature.

## Build from source

Requires Rust (stable) and the Tauri CLI (`cargo install tauri-cli --version "^2"`).

```powershell
cargo tauri build
```

Releases are made with `scripts/release.ps1` (see `scripts/README-release.md`).
