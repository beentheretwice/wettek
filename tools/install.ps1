param(
  [string]$InstallDir = "$env:LOCALAPPDATA\Programs\Notes",
  [string]$RepoRoot = (Split-Path -Parent $PSScriptRoot)
)
$ErrorActionPreference = "Stop"

$exe = Join-Path $RepoRoot "target\release\notes.exe"
if (-not (Test-Path $exe)) { throw "release exe missing: run cargo build --release first" }

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
Copy-Item $exe (Join-Path $InstallDir "notes.exe") -Force
$legacy = "$env:LOCALAPPDATA\Programs\wettek"
if (Test-Path $legacy) { Remove-Item -Recurse -Force $legacy }

$toolsLink = Join-Path $InstallDir "tools"
if (-not (Test-Path $toolsLink)) {
  New-Item -ItemType Junction -Path $toolsLink -Target (Join-Path $RepoRoot "tools") | Out-Null
}

foreach ($f in @("vocab.txt", "vocab.local.txt")) {
  $src = Join-Path $RepoRoot $f
  $dst = Join-Path $InstallDir $f
  if ((Test-Path $src) -and -not (Test-Path $dst)) {
    New-Item -ItemType HardLink -Path $dst -Target $src | Out-Null
  }
}

$recordings = Join-Path $env:APPDATA "wettek\recordings"
$repoRecordings = Join-Path $RepoRoot "recordings"
New-Item -ItemType Directory -Force -Path (Split-Path $recordings) | Out-Null
if (-not (Test-Path $recordings) -and (Test-Path $repoRecordings)) {
  New-Item -ItemType Junction -Path $recordings -Target $repoRecordings | Out-Null
}

$lnkPath = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Notes.lnk"
$legacyLnk = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\wettek.lnk"
if (Test-Path $legacyLnk) { Remove-Item -Force $legacyLnk }
$shell = New-Object -ComObject WScript.Shell
$lnk = $shell.CreateShortcut($lnkPath)
$lnk.TargetPath = Join-Path $InstallDir "notes.exe"
$lnk.WorkingDirectory = $InstallDir
$lnk.Description = "Notes meeting recorder"
$lnk.Save()

Write-Output "installed: $InstallDir"
Write-Output "shortcut:  $lnkPath"
Write-Output "recordings: $recordings -> $repoRecordings"
