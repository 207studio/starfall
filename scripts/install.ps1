$ErrorActionPreference = "Stop"

$InstallDir = if ($env:STARFALL_INSTALL_DIR) { $env:STARFALL_INSTALL_DIR } else { Join-Path $env:USERPROFILE ".local\bin" }
$RootDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

Write-Host "Building Starfall Blood CLI and Windows native helpers..."
Push-Location $RootDir
try {
    New-Item -ItemType Directory -Force -Path ".blood\bin" | Out-Null
    vein blood build cli --release -o ".blood\bin\starfall.exe"
    Copy-Item -Force ".blood\bin\starfall.exe" (Join-Path $InstallDir "starfall.exe")
    Write-Host "Installed $(Join-Path $InstallDir 'starfall.exe')"

    Push-Location "platforms\windows"
    try {
        .\build.ps1
    } finally {
        Pop-Location
    }

    foreach ($bin in @("starfall-os-windows.exe", "starfall-overlay.exe", "starfall-hud.exe", "WebView2Loader.dll")) {
        $src = Join-Path $RootDir "platforms\windows\build\$bin"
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
Write-Host "  starfall up"
