param(
    [Parameter(Mandatory = $false)]
    [string]$SetVersion = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$TauriConfPath = Join-Path $RepoRoot "apps\desktop\src-tauri\tauri.conf.json"

$tauriJson = Get-Content $TauriConfPath -Raw | ConvertFrom-Json
$current = $tauriJson.version

if ([string]::IsNullOrWhiteSpace($SetVersion)) {
    $parts = $current.Split('.')
    if ($parts.Length -ne 3) {
        throw "Versión actual inválida: $current"
    }
    $next = "{0}.{1}.{2}" -f $parts[0], $parts[1], ([int]$parts[2] + 1)
} else {
    $next = $SetVersion.TrimStart('v')
}

Write-Host "==> Actualizando versión: $current -> $next" -ForegroundColor Green

# 1. tauri.conf.json
$content = Get-Content $TauriConfPath -Raw
$content = $content -replace '"version"\s*:\s*"[^"]+"', ('"version": "' + $next + '"')
Set-Content -Path $TauriConfPath -Value $content -NoNewline -Encoding UTF8

# 2. apps/desktop/src-tauri/Cargo.toml
$desktopCargo = Join-Path $RepoRoot "apps\desktop\src-tauri\Cargo.toml"
$content = Get-Content $desktopCargo -Raw
$content = $content -replace '(?m)^version\s*=\s*"[^"]+"', ('version = "' + $next + '"')
Set-Content -Path $desktopCargo -Value $content -NoNewline -Encoding UTF8

# 3. Root Cargo.toml ([workspace.package])
$rootCargo = Join-Path $RepoRoot "Cargo.toml"
$content = Get-Content $rootCargo -Raw
$content = $content -replace '(?ms)(\[workspace\.package\].*?^version\s*=\s*")[^"]+(")', ('${1}' + $next + '${2}')
Set-Content -Path $rootCargo -Value $content -NoNewline -Encoding UTF8

# 4. frontend/package.json
$frontPkg = Join-Path $RepoRoot "frontend\package.json"
$content = Get-Content $frontPkg -Raw
$content = $content -replace '(?m)^(\s*"version"\s*:\s*")[^"]+(")', ('${1}' + $next + '${2}')
Set-Content -Path $frontPkg -Value $content -NoNewline -Encoding UTF8

Write-Host "==> Versión actualizada a $next en todos los manifiestos." -ForegroundColor Cyan
Write-Output $next
