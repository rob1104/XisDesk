param(
    [Parameter(Mandatory = $false)]
    [string]$ServerHost = "robbie@xis.myftp.biz",
    [Parameter(Mandatory = $false)]
    [string]$RemoteDir = "~/XisDesk/updates",
    [Parameter(Mandatory = $false)]
    [string]$Notes = "Mejoras y correcciones de XisDesk.",
    [Parameter(Mandatory = $false)]
    [switch]$NoBump
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$TauriDir = Join-Path $RepoRoot "apps\desktop\src-tauri"

if (-not $NoBump) {
    $null = & (Join-Path $PSScriptRoot "bump-version.ps1")
}

$tauriJson = Get-Content (Join-Path $TauriDir "tauri.conf.json") -Raw | ConvertFrom-Json
$Version = $tauriJson.version

Write-Host "==> Compilando XisDesk v$Version (instalable NSIS + portable)..." -ForegroundColor Green
Push-Location $TauriDir
try {
    cargo tauri build
    if ($LASTEXITCODE -ne 0) {
        throw "cargo tauri build falló con código $LASTEXITCODE. No se subió ninguna actualización."
    }
} finally {
    Pop-Location
}

$PortableExe = Join-Path $TauriDir "target\release\xisdesk-desktop.exe"
if (-not (Test-Path $PortableExe)) {
    throw "No se encontró el ejecutable portable en: $PortableExe"
}

$NsisDir = Join-Path $TauriDir "target\release\bundle\nsis"
$SetupExe = Get-ChildItem -Path $NsisDir -Filter "*-setup.exe" | Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (-not $SetupExe) {
    throw "No se encontró el instalador NSIS en: $NsisDir"
}

$HashPortable = (Get-FileHash -Path $PortableExe -Algorithm SHA256).Hash.ToLower()
$HashSetup = (Get-FileHash -Path $SetupExe.FullName -Algorithm SHA256).Hash.ToLower()

$StageDir = Join-Path $env:TEMP "xisdesk-release-$Version"
if (Test-Path $StageDir) { Remove-Item $StageDir -Recurse -Force }
New-Item -ItemType Directory -Path $StageDir | Out-Null

$StagedPortable = Join-Path $StageDir "xisdesk-portable.exe"
$StagedSetup = Join-Path $StageDir "xisdesk-setup.exe"
Copy-Item $PortableExe $StagedPortable
Copy-Item $SetupExe.FullName $StagedSetup

$Manifest = [ordered]@{
    version          = $Version
    notes            = $Notes
    sha256_portable  = $HashPortable
    portable_url     = "/v1/updates/download/xisdesk-portable.exe"
    sha256_installer = $HashSetup
    installer_url    = "/v1/updates/download/xisdesk-setup.exe"
    published_at     = (Get-Date).ToUniversalTime().ToString("o")
}
$ManifestPath = Join-Path $StageDir "latest.json"
$Manifest | ConvertTo-Json -Depth 4 | Set-Content -Path $ManifestPath -Encoding UTF8

Write-Host "==> Subiendo release v$Version a ${ServerHost}:${RemoteDir}..." -ForegroundColor Cyan
ssh $ServerHost "mkdir -p $RemoteDir"
scp $StagedPortable $StagedSetup $ManifestPath "${ServerHost}:${RemoteDir}/"

Write-Host ""
Write-Host "==========================================================" -ForegroundColor Green
Write-Host "  Actualizacion XisDesk v$Version publicada correctamente"
Write-Host "==========================================================" -ForegroundColor Green
Write-Host "  Portable  : $HashPortable"
Write-Host "  Instalador: $HashSetup"
Write-Host "  Endpoint  : http://xis.myftp.biz:8443/v1/updates/latest"
Write-Host "==========================================================" -ForegroundColor Green
