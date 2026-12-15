# Builds the plugin and copies the wasm into publish/.
#   .\build.ps1              -> publish\hub-core-v<version>.wasm
$ErrorActionPreference = "Stop"
$root = $PSScriptRoot
Push-Location $root
try {
    $version = (Select-String -Path (Join-Path $root "Cargo.toml") -Pattern '^version\s*=\s*"(.+)"' |
        Select-Object -First 1).Matches[0].Groups[1].Value

    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

    $wasm = Join-Path $root "target\wasm32-wasip2\release\hub_core.wasm"
    $outDir = Join-Path $root "publish"
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
    $out = Join-Path $outDir "hub-core-v$version.wasm"
    Copy-Item $wasm $out -Force

    $size = [math]::Round((Get-Item $out).Length / 1KB)
    Write-Output "built $out ($size KB)"
}
finally {
    Pop-Location
}