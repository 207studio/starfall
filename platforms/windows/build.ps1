$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$version = '1.0.4402.50'
$sha256 = 'ce932a5fc2e49a050839434eec3d31f8ff0b7cb8e2ffcc79cb541b256f4b1f2b'
$deps = Join-Path $PSScriptRoot 'deps'
$package = Join-Path $deps "webview2-$version.zip"
$sdk = Join-Path $deps "webview2-$version"
$build = Join-Path $PSScriptRoot 'build'
$dist = Join-Path $PSScriptRoot 'dist'

function Invoke-Tool([string]$Name, [string[]]$Arguments) {
    & $Name @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Name failed with exit code $LASTEXITCODE" }
}

New-Item -ItemType Directory -Force $deps | Out-Null
if (-not (Test-Path $package)) {
    Invoke-WebRequest -UseBasicParsing -OutFile $package "https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/$version/microsoft.web.webview2.$version.nupkg"
}
if ((Get-FileHash -Algorithm SHA256 $package).Hash.ToLowerInvariant() -ne $sha256) {
    Remove-Item $package
    throw 'WebView2 package SHA-256 mismatch'
}
if (Test-Path $sdk) { Remove-Item -Recurse -Force $sdk }
Expand-Archive -Path $package -DestinationPath $sdk

Invoke-Tool cmake @('-S', $PSScriptRoot, '-B', $build, "-DWEBVIEW2_DIR=$($sdk -replace '\\','/')", '-DCMAKE_BUILD_TYPE=Release')
Invoke-Tool cmake @('--build', $build, '--config', 'Release')
Invoke-Tool ctest @('--test-dir', $build, '-C', 'Release', '--output-on-failure')

New-Item -ItemType Directory -Force $dist | Out-Null
foreach ($name in 'starfall-overlay.exe', 'starfall-hud.exe', 'starfall-os-windows.exe') {
    $binary = Join-Path $build "Release\$name"
    if (-not (Test-Path $binary)) { $binary = Join-Path $build $name }
    Copy-Item $binary $dist
}
Copy-Item (Join-Path $sdk 'build\native\x64\WebView2Loader.dll') $dist
Copy-Item (Join-Path $sdk 'LICENSE.txt') (Join-Path $dist 'WebView2Loader.LICENSE.txt')
