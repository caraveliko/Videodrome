#Requires -Version 5.1
<#
.SYNOPSIS
    Genera los manifiestos de distribución para Scoop (bucket/videodrome.json) y
    Windows Package Manager (dist/winget/*.yaml) a partir de los artefactos de dist/.
#>
param(
    [Parameter(Mandatory = $false)]
    [string]$Version = "",

    [Parameter(Mandatory = $false)]
    [string]$Repository = "caraveliko/Videodrome"
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$DistDir = Join-Path $Root "dist"

if ([string]::IsNullOrWhiteSpace($Version)) {
    $CargoToml = Get-Content (Join-Path $Root "Cargo.toml") -Raw
    if ($CargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        throw "No se pudo determinar la versión desde Cargo.toml"
    }
}
$Version = $Version.TrimStart('v')
$Tag = "v$Version"

function Get-Sha256FromArtifact {
    param([string]$ArtifactPath)
    $ShaFile = "$ArtifactPath.sha256"
    if (Test-Path $ShaFile) {
        $Raw = (Get-Content $ShaFile -Raw).Trim()
        return ($Raw -split '\s+')[0].ToLowerInvariant()
    }
    if (Test-Path $ArtifactPath) {
        return (Get-FileHash -Path $ArtifactPath -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    throw "No se encontró el artefacto ni su archivo .sha256: $ArtifactPath"
}

$ZipPath = Join-Path $DistDir "Videodrome-Server-Windows-x64.zip"
$SetupPath = Join-Path $DistDir "Videodrome-Setup-$Version-x64.exe"
$ZipSha = Get-Sha256FromArtifact -ArtifactPath $ZipPath
$SetupSha = Get-Sha256FromArtifact -ArtifactPath $SetupPath

# 1. Actualizar manifiesto Scoop (bucket/videodrome.json)
$BucketDir = Join-Path $Root "bucket"
if (!(Test-Path $BucketDir)) {
    New-Item -ItemType Directory -Path $BucketDir | Out-Null
}
$ScoopPath = Join-Path $BucketDir "videodrome.json"
$ScoopManifest = [ordered]@{
    version      = $Version
    description  = "Cliente P2P híbrido moderno en Rust (eD2K, Kad DHT y BitTorrent) con WebUI integrada y automatización multimedia."
    homepage     = "https://github.com/$Repository"
    license      = "GPL-2.0-or-later"
    architecture = [ordered]@{
        "64bit" = [ordered]@{
            url  = "https://github.com/$Repository/releases/download/$Tag/Videodrome-Server-Windows-x64.zip"
            hash = $ZipSha
        }
    }
    bin          = @("mule-daemon.exe", "mule-cli.exe")
    shortcuts    = @(@("mule-daemon.exe", "Videodrome"))
    checkver     = "github"
    autoupdate   = [ordered]@{
        architecture = [ordered]@{
            "64bit" = [ordered]@{
                url  = "https://github.com/$Repository/releases/download/v`$version/Videodrome-Server-Windows-x64.zip"
                hash = [ordered]@{
                    url = "`$url.sha256"
                }
            }
        }
    }
}
$ScoopManifest | ConvertTo-Json -Depth 6 | Set-Content -Path $ScoopPath -Encoding UTF8
Write-Host "[OK] Manifiesto Scoop generado en $ScoopPath (SHA256: $ZipSha)" -ForegroundColor Green

# 2. Generar manifiestos Winget en dist/winget/
$WingetDir = Join-Path $DistDir "winget"
if (!(Test-Path $WingetDir)) {
    New-Item -ItemType Directory -Path $WingetDir | Out-Null
}
$PkgId = "caraveliko.Videodrome"
$SetupUrl = "https://github.com/$Repository/releases/download/$Tag/Videodrome-Setup-$Version-x64.exe"

@"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.version.1.6.0.schema.json
PackageIdentifier: $PkgId
PackageVersion: $Version
DefaultLocale: es-ES
ManifestType: version
ManifestVersion: 1.6.0
"@ | Set-Content -Path (Join-Path $WingetDir "$PkgId.yaml") -Encoding UTF8

@"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.installer.1.6.0.schema.json
PackageIdentifier: $PkgId
PackageVersion: $Version
Platform:
- Windows.Desktop
InstallerType: inno
Scope: user
UpgradeBehavior: install
Installers:
- Architecture: x64
  InstallerUrl: $SetupUrl
  InstallerSha256: $($SetupSha.ToUpperInvariant())
ManifestType: installer
ManifestVersion: 1.6.0
"@ | Set-Content -Path (Join-Path $WingetDir "$PkgId.installer.yaml") -Encoding UTF8

@"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.defaultLocale.1.6.0.schema.json
PackageIdentifier: $PkgId
PackageVersion: $Version
PackageLocale: es-ES
Publisher: Laurent Geynet "Loulach"
PublisherUrl: https://github.com/$Repository
PackageName: Videodrome
PackageUrl: https://github.com/$Repository
License: GPL-2.0-or-later
LicenseUrl: https://github.com/$Repository/blob/master/LICENSE
ShortDescription: Cliente P2P híbrido en Rust (eD2K, Kad DHT y BitTorrent) con WebUI y automatización multimedia.
Tags:
- ed2k
- kademlia
- bittorrent
- p2p
- rust
ManifestType: defaultLocale
ManifestVersion: 1.6.0
"@ | Set-Content -Path (Join-Path $WingetDir "$PkgId.locale.es-ES.yaml") -Encoding UTF8

Write-Host "[OK] Manifiestos Winget generados en $WingetDir" -ForegroundColor Green
