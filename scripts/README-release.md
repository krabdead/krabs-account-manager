# Releasing Krab's Account Manager

One-time setup:
1. Install tauri-cli: `cargo install tauri-cli --version "^2"`.
2. Make the updater signing key (no password; keep it secret, never commit it):
   `cargo tauri signer generate -w $env:USERPROFILE\.tauri\krab-updater.key --ci -p ""`
   Put the printed PUBLIC key in `plugins.updater.pubkey` in tauri.conf.json.
3. Sign in to GitHub once: `gh auth login` (gh lives in C:\Program Files\GitHub CLI).
4. Create the public repo `<you>/krabs-account-manager`, set `origin`, push once.
   The updater endpoint must be
   `https://github.com/<you>/krabs-account-manager/releases/latest/download/latest.json`.

To release (from the rust-app folder):
- Test run (builds, no git/GitHub changes): `.\scripts\release.ps1 -Version 0.2.0 -DryRun`
- Real run: `.\scripts\release.ps1 -Version 0.2.0 -Notes "What changed"`

It bumps tauri.conf.json and Cargo.toml, builds the signed NSIS installer into C:\rt,
writes latest.json, commits, tags v0.2.0, pushes, and creates the GitHub release.
Installed apps see the new version and ask to update.
