# Update log

What changed in each version of Krab's Account Manager. Newest first.

## 2.0.1

### Fixes
- Drop detection no longer alerts on sentences that just mention a rarity (like "those mythics are awakened").
  For Anime Pixel Legends a drop counts only when the rarity starts its line, like "MYTHIC - RAID BOSS"
- Alerts, History and Discord now show the item name, like "Mythic: Arsenal Horror Rifle"
- New "Limited (exclusive)" tier for Anime Pixel Legends
- Per-game "ignore lines with" phrases to stop false alerts
- Drop detection and Test scan now work on the Games page: it has its own Live windows panel, so the
  Roblox windows keep drawing (before, they were minimized and couldn't be read)

## 2.0.0 — the big update

### New

- Games tab: watch specific games such as Anime Pixel Legends. It reads the Roblox window text with
  Windows' built-in OCR (screen reading only, no tampering) and detects rare drops from a checklist you pick
- Rarity tiers with colours and sounds
- Drop screenshots and a gallery
- Drop stats
- Discord alerts with the drop screenshot
- Account search, filter and sort, plus drag to reorder
- Expired-login alerts and a "Log in again" button that keeps your labels
- Playtime stats (per account and per game) on the History page

### Fixes
- Closing Roblox with its own X no longer triggers auto-rejoin
- Mute keeps working during a rejoin
- The login window closes when the app goes to the tray
- Re-adding an account keeps its labels
- Auto-rejoin joins the game again instead of the same dead server, and no longer gives up because of your own launches
- After a crash, auto-rejoin no longer misses Roblox when Windows reuses its process id
- Private links with "/Games/" in them open the private server, not the public game
- A failed save now shows an error instead of losing your change on restart
- A damaged settings or history file is backed up before anything overwrites it
- Only accounts you can see launch while a search or filter is on
- Many smaller fixes from three full bug-hunt passes

### Safety
- The Roblox login window can only open roblox.com pages
- Each window may only use the app commands it needs
- Your Discord webhook link stays out of backups and is never shown in full

## 1.2.0

- Launch presets and a session timer
- Mini always-on-top switcher bar to jump between accounts
- Mute and slow down the Roblox windows you're not using (Windows volume and priority only)
- Tray icon, close to tray, start with Windows, adjustable wait between launches
- Password strength check and a themed update progress screen

## 1.1.1

- Fix: leaving the Dashboard now minimizes the docked Roblox windows (they come back when you return)
  instead of leaving them floating over the other pages

## 1.1.0

- Server browser: pick a public server (players, ping) and send accounts there
- Real Roblox avatars for accounts and icons for saved games
- Themes: Obsidian, Crimson, Ocean, Emerald, Gold, plus a darker mode
- Backup export/import of labels and settings (logins are never in the file)
- History of launches, crashes and rejoins
- Installer artwork

## 1.0.0

- First release
- Save accounts behind one master password and launch many at once
- Dashboard that docks the Roblox windows into the app, with pages and fullscreen
- Same server for all, join a friend by username, private server links
- Account status: online / in game, Robux, expired-login warning
- Groups, notes and colours for accounts
- Auto-rejoin when a client crashes
- Global hotkeys
- Automatic signed updates from this repository's releases
