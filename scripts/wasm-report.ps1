# Reports size, SHA-256 and the WIT ABI version of a built hub-core wasm.
# The ABI version is the number the Pumpkin Market shows — it is not the
# Cargo version of pumpkin-plugin-api.
#
#   .\scripts\wasm-report.ps1
#   .\scripts\wasm-report.ps1 -Path .\publish\hub-core-v2.2.0.wasm
param(
    [string]$Path
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

if (-not $Path) {
    $built = Get-ChildItem (Join-Path $root "publish") -Filter "hub-core-*.wasm" -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if (-not $built) {
        $built = Get-Item (Join-Path $root "target\wasm32-wasip2\release\hub_core.wasm") -ErrorAction SilentlyContinue
    }
    if (-not $built) { throw "no wasm found - run build.ps1 first" }
    $Path = $built.FullName
}

$file = Get-Item -LiteralPath $Path
$bytes = [IO.File]::ReadAllBytes($file.FullName)
$ascii = [Text.Encoding]::ASCII.GetString($bytes)

# pumpkin:plugin/<interface>@<version> appears once per imported/exported interface.
$matches = [regex]::Matches($ascii, 'pumpkin:plugin/([a-z0-9-]+)@(\d+\.\d+\.\d+)')
$versions = $matches | ForEach-Object { $_.Groups[2].Value } | Sort-Object -Unique
$interfaces = $matches | ForEach-Object { $_.Groups[1].Value } | Sort-Object -Unique

$abiMap = @{
    "0.1.0" = "pumpkin-plugin-api 0.2.x  (Pumpkin 0.2.x / MC 26.3)"
    "0.2.0" = "pumpkin-plugin-api 0.3.0  (Pumpkin 0.3.0 / MC 26.4)"
}

$sizeKb = [math]::Round($file.Length / 1KB, 1)
$sha = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash

"file       : $($file.Name)"
"size       : $sizeKb KB ($($file.Length) bytes)"
"sha256     : $sha"

if (-not $versions) {
    "abi        : not found - is this a Pumpkin plugin component?"
    exit 1
}

foreach ($v in $versions) {
    $note = $abiMap[$v]
    if (-not $note) { $note = "unknown ABI" }
    "abi        : $v  ->  $note"
}
if ($versions.Count -gt 1) {
    "warning    : mixed ABI versions in one component: $($versions -join ', ')"
}

"interfaces : $($interfaces.Count) - $($interfaces -join ', ')"

if ($interfaces -notcontains "metadata") {
    "warning    : no pumpkin:plugin/metadata interface - the host will not load this"
    exit 1
}