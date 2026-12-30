$ErrorActionPreference = "Stop"

$InstallDir = if ($env:STARFALL_INSTALL_DIR) { $env:STARFALL_INSTALL_DIR } else { Join-Path $env:USERPROFILE ".local\bin" }
$RootDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$InstallDir = (Resolve-Path $InstallDir).Path
$WebDir = Join-Path $InstallDir "web"

Write-Host "Building Starfall Blood CLI and Windows native helpers..."
Push-Location $RootDir
try {
    New-Item -ItemType Directory -Force -Path ".blood\bin" | Out-Null
    vein blood build cli --release -o ".blood\bin\starfall.exe"
    if ($LASTEXITCODE -ne 0) { throw "vein blood build failed with exit code $LASTEXITCODE" }
    Copy-Item -Force ".blood\bin\starfall.exe" (Join-Path $InstallDir "starfall.exe")
    Write-Host "Installed $(Join-Path $InstallDir 'starfall.exe')"

    Push-Location "platforms\windows"
    try {
        .\build.ps1
    } finally {
        Pop-Location
    }

    foreach ($bin in @("starfall-os-windows.exe", "starfall-overlay.exe", "starfall-hud.exe", "WebView2Loader.dll")) {
        $candidates = @(
            (Join-Path $RootDir "platforms\windows\dist\$bin"),
            (Join-Path $RootDir "platforms\windows\build\Release\$bin"),
            (Join-Path $RootDir "platforms\windows\build\$bin")
        )
        $src = $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
        if (-not $src) { throw "Required file $bin is missing after build. Checked: $($candidates -join ', ')" }
        Copy-Item -Force -LiteralPath $src (Join-Path $InstallDir $bin)
        Write-Host "Installed $(Join-Path $InstallDir $bin)"
    }

    New-Item -ItemType Directory -Force -Path $WebDir | Out-Null
    Copy-Item -Recurse -Force (Join-Path $RootDir "web\*") $WebDir
    if (-not (Test-Path -LiteralPath (Join-Path $WebDir "index.html") -PathType Leaf)) { throw "Web assets are missing from $WebDir" }
    Write-Host "Installed $WebDir"
} finally {
    Pop-Location
}

Write-Host ""
Write-Host "Done. Ensure $InstallDir is on your PATH, then run:"
Write-Host "  starfall doctor"
Write-Host "  starfall up --web-dir `"$WebDir`" --bridge-bin `"$(Join-Path $InstallDir 'starfall-os-windows.exe')`" --overlay-bin `"$(Join-Path $InstallDir 'starfall-overlay.exe')`" --hud-bin `"$(Join-Path $InstallDir 'starfall-hud.exe')`""
