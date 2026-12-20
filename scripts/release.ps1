param(
  [Parameter(Mandatory = $true)][string]$Version,
  [string]$Notes = "",
  [switch]$DryRun
)
# Continue, not Stop: Windows PowerShell 5.1 turns native tools' stderr progress into errors.
# Failures are caught by Check (exit codes) and explicit throws instead.
$ErrorActionPreference = "Continue"
$proj = Split-Path -Parent $PSScriptRoot
$utf8 = New-Object System.Text.UTF8Encoding($false)

function Check($what) { if ($LASTEXITCODE -ne 0) { throw "$what failed (exit $LASTEXITCODE)" } }

# tools (may not be on PATH)
$env:Path = "$env:USERPROFILE\.cargo\bin;C:\Program Files\GitHub CLI;$env:Path"

# 1. validate + bump version
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Version must look like 1.2.3" }
$confPath = Join-Path $proj "tauri.conf.json"
$tomlPath = Join-Path $proj "Cargo.toml"
$conf = [IO.File]::ReadAllText($confPath)
if ($conf -notmatch '(?m)^(\s*"version"\s*:\s*")(\d+\.\d+\.\d+)(")') { throw "no version in tauri.conf.json" }
if ([version]$Version -le [version]$Matches[2]) { throw "Version $Version must be greater than current $($Matches[2])" }
$re1 = New-Object System.Text.RegularExpressions.Regex('(?m)^(\s*"version"\s*:\s*")[^"]*(")')
[IO.File]::WriteAllText($confPath, $re1.Replace($conf, ('${1}' + $Version + '${2}'), 1), $utf8)
$toml = [IO.File]::ReadAllText($tomlPath)
$re2 = New-Object System.Text.RegularExpressions.Regex('(?m)^(version\s*=\s*")[^"]*(")')
if (-not $re2.IsMatch($toml)) { throw "no version in Cargo.toml" }
[IO.File]::WriteAllText($tomlPath, $re2.Replace($toml, ('${1}' + $Version + '${2}'), 1), $utf8)

# 2. build + sign
$keyPath = Join-Path $env:USERPROFILE ".tauri\krab-updater.key"
if (-not (Test-Path $keyPath)) { throw "Missing signing key $keyPath (see README-release.md)" }
$env:CARGO_TARGET_DIR = "C:\rt"
Push-Location $proj
try {
  $env:TAURI_SIGNING_PRIVATE_KEY = [IO.File]::ReadAllText($keyPath)
  $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""
  cargo tauri build; Check "cargo tauri build"
} finally {
  # never leave the key in the caller's session
  Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY, Env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD -ErrorAction SilentlyContinue
  Pop-Location
}

# 3. latest.json
$exe = Get-ChildItem "C:\rt\release\bundle\nsis" -Filter "*_$($Version)_x64-setup.exe" | Select-Object -First 1
if (-not $exe) { throw "setup exe for $Version not found in C:\rt\release\bundle\nsis" }
$sigFile = $exe.FullName + ".sig"
if (-not (Test-Path $sigFile)) { throw "missing $sigFile (is createUpdaterArtifacts on and the key set?)" }
$sig = ([IO.File]::ReadAllText($sigFile)).Trim()

$repoRoot = (git -C $proj rev-parse --show-toplevel); Check "git rev-parse"
$owner = $null
Push-Location $repoRoot
try { $owner = (gh repo view --json nameWithOwner -q .nameWithOwner) } catch { }
Pop-Location
if (-not $owner -or $LASTEXITCODE -ne 0) {
  if ($DryRun) { $owner = "OWNER/krabs-account-manager" } else { throw "gh repo view failed (run gh auth login; is the repo created?)" }
}
$owner = "$owner".Trim()

$outDir = "C:\rt\release-assets"
New-Item -ItemType Directory -Force $outDir | Out-Null
$assetName = "Krabs-Account-Manager_$($Version)_x64-setup.exe"
$asset = Join-Path $outDir $assetName
Copy-Item $exe.FullName $asset -Force
if (-not $Notes) { $Notes = "Release v$Version" }
$json = [ordered]@{
  version  = $Version
  notes    = $Notes
  pub_date = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
  platforms = [ordered]@{
    "windows-x86_64" = [ordered]@{
      signature = $sig
      url       = "https://github.com/$owner/releases/download/v$Version/" + [uri]::EscapeDataString($assetName)
    }
  }
} | ConvertTo-Json -Depth 5
$latest = Join-Path $outDir "latest.json"
[IO.File]::WriteAllText($latest, $json, $utf8)
Write-Host "Built $assetName and $latest"

if ($DryRun) { Write-Host "DryRun: skipped git commit/tag/push and gh release."; exit 0 }

# 4. commit, tag, push, release
Push-Location $repoRoot
try {
  git add -A; Check "git add"
  git commit -m "Release v$Version"; Check "git commit"
  git tag "v$Version"; Check "git tag"
  git push origin HEAD; Check "git push"
  git push origin "v$Version"; Check "git push tag"
  gh release create "v$Version" $asset $latest --title "v$Version" --notes $Notes --latest; Check "gh release create"
  # 5.
  Write-Host "Released: https://github.com/$owner/releases/tag/v$Version"
} finally { Pop-Location }
