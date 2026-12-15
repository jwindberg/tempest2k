# Puts Tempest 2000 in the Start menu, for this user: a shortcut to
# %USERPROFILE%\.cargo\bin\tempest2k.exe with the app icon.
# Rerun after installing a new version if the program has moved.
#   powershell -ExecutionPolicy Bypass -File tools\install_desktop.ps1
$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot

$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$found = Get-Command tempest2k -ErrorAction SilentlyContinue
$bin = if ($found) { $found.Source } else { Join-Path $cargoHome 'bin\tempest2k.exe' }
if (-not (Test-Path $bin)) {
    [Console]::Error.WriteLine("tempest2k isn't installed yet; run tools\install.ps1 first.")
    exit 1
}

$dataDir = Join-Path $env:APPDATA 'tempest2k'
New-Item -ItemType Directory -Force -Path $dataDir | Out-Null
$iconDest = Join-Path $dataDir 'icon.ico'
$iconSrc = Join-Path $Root 'packaging\icon.ico'
if (Test-Path $iconSrc) {
    Copy-Item -Force $iconSrc $iconDest
}

$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'Tempest 2000.lnk'
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($link)
$shortcut.TargetPath = $bin
$shortcut.WorkingDirectory = $env:USERPROFILE
if (Test-Path $iconDest) {
    $shortcut.IconLocation = "$iconDest,0"
} else {
    $shortcut.IconLocation = "$bin,0"
}
$shortcut.Description = 'Tempest 2000 (1994 Atari Jaguar) recreated in Rust'
$shortcut.Save()
Write-Host "Tempest 2000 is in the Start menu, running $bin."
