param(
  [string]$InstallDir = "$env:LOCALAPPDATA\Programs\WettekNotes",
  [string]$RepoRoot = (Split-Path -Parent $PSScriptRoot)
)
$ErrorActionPreference = "Stop"

$exe = Join-Path $RepoRoot "target\release\WettekNotes.exe"
if (-not (Test-Path $exe)) { throw "release exe missing: run cargo build --release first" }

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
Copy-Item $exe (Join-Path $InstallDir "WettekNotes.exe") -Force

$toolsLink = Join-Path $InstallDir "tools"
$junctionModels = $null
if (Test-Path $toolsLink) {
  $item = Get-Item $toolsLink -Force
  if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
    $candidate = Join-Path $item.Target "models"
    if (Test-Path $candidate) { $junctionModels = $candidate }
    [System.IO.Directory]::Delete($toolsLink)
  }
}
New-Item -ItemType Directory -Force -Path $toolsLink | Out-Null
if ($junctionModels -and -not (Test-Path (Join-Path $toolsLink "models"))) {
  New-Item -ItemType Junction -Path (Join-Path $toolsLink "models") -Target $junctionModels | Out-Null
}
foreach ($rel in @("tools\transcribe.py", "tools\tune_whisper.py", "tools\get-models.ps1", "requirements.txt")) {
  $src = Join-Path $RepoRoot $rel
  if (Test-Path $src) {
    Copy-Item $src (Join-Path $InstallDir $rel) -Force
  }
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
$shell = New-Object -ComObject WScript.Shell
$lnk = $shell.CreateShortcut($lnkPath)
$lnk.TargetPath = Join-Path $InstallDir "WettekNotes.exe"
$lnk.WorkingDirectory = $InstallDir
$lnk.Description = "Notes meeting recorder"
$lnk.IconLocation = (Join-Path $InstallDir "WettekNotes.exe") + ",0"
$lnk.Save()

Write-Output "installed: $InstallDir"
Write-Output "shortcut:  $lnkPath"
Write-Output "recordings: $recordings -> $repoRecordings"
