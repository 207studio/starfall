$ErrorActionPreference = "Stop"

$InstallDir = if ($env:STARFALL_INSTALL_DIR) { $env:STARFALL_INSTALL_DIR } else { Join-Path $env:USERPROFILE ".local\bin" }
$RootDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

Write-Host "Building Starfall release binaries (starfall, starfall-overlay, starfall-hud)..."
Push-Location $RootDir
try {
    cargo build --release --locked -p sf-cli -p sf-overlay -p sf-hud
    foreach ($bin in @("starfall.exe", "starfall-overlay.exe", "starfall-hud.exe")) {
        $src = Join-Path $RootDir "target\release\$bin"
        if (Test-Path $src) {
            Copy-Item -Force $src (Join-Path $InstallDir $bin)
            Write-Host "Installed $(Join-Path $InstallDir $bin)"
        }
    }
} finally {
    Pop-Location
}

Write-Host ""
Write-Host "Done. Ensure $InstallDir is on your PATH, then run:"
Write-Host "  starfall doctor"
Write-Host "  starfall hud"
