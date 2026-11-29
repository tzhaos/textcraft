# Builds and packages TextCraft for Windows (MSI + portable ZIP) using official
# ArtCraft / craft-update asset naming conventions:
#   textcraft-<version>-windows-<arch>.msi
#   textcraft-<version>-windows-<arch>-portable.zip

param(
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64",
    [string]$Version = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..")
Set-Location $RepoRoot

if ([string]::IsNullOrWhiteSpace($Version)) {
    if (-not [string]::IsNullOrWhiteSpace($env:TEXTCRAFT_VERSION)) {
        $Version = $env:TEXTCRAFT_VERSION
    } elseif (-not [string]::IsNullOrWhiteSpace($env:VERSION)) {
        $Version = $env:VERSION
    } else {
        $cargoToml = Get-Content (Join-Path $RepoRoot "Cargo.toml") -Raw
        if ($cargoToml -match '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') {
            $Version = $Matches[1]
        } else {
            throw "Could not resolve version from Cargo.toml"
        }
    }
}
$Version = $Version.TrimStart("v")

$Target = if ($Arch -eq "arm64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }
$WixArch = if ($Arch -eq "arm64") { "arm64" } else { "x64" }

# WiX ProductVersion requires numeric Major.Minor.Patch (no prerelease suffix).
$MsiVersion = ($Version -split '-')[0]

Write-Host ">>> Building TextCraft v$Version for Windows $Arch ($Target)"
cargo build --release --locked --target $Target -p textcraft -p textcraft-cli
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

$TargetDir = Join-Path $RepoRoot "target\$Target\release"
$GuiExe = Join-Path $TargetDir "textcraft.exe"
$CliExe = Join-Path $TargetDir "textcraft-cli.exe"
if (-not (Test-Path $GuiExe)) { throw "Missing $GuiExe" }
if (-not (Test-Path $CliExe)) { throw "Missing $CliExe" }

# Optional Authenticode signing when official craft-common-actions signing script is configured.
if (-not [string]::IsNullOrWhiteSpace($env:CRAFT_SIGN_SCRIPT) -and (Test-Path $env:CRAFT_SIGN_SCRIPT)) {
    Write-Host ">>> Signing Windows executables via CRAFT_SIGN_SCRIPT"
    & $env:CRAFT_SIGN_SCRIPT $GuiExe $CliExe
    if ($LASTEXITCODE -ne 0) { throw "Signing executables failed" }
}

$DistDir = Join-Path $RepoRoot "dist\release"
New-Item -ItemType Directory -Force -Path $DistDir | Out-Null

# 1. Portable ZIP (exact layout expected by craft-update Windows self-update: exe + portable.txt at top level).
$StageDir = Join-Path $RepoRoot "target\package-stage\windows-$Arch"
if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

Copy-Item $GuiExe (Join-Path $StageDir "textcraft.exe")
Copy-Item $CliExe (Join-Path $StageDir "textcraft-cli.exe")
Set-Content -Path (Join-Path $StageDir "portable.txt") -Value "TextCraft portable mode marker for craft-update self-updating." -Encoding UTF8
foreach ($doc in @("LICENSE-MIT", "LICENSE-APACHE", "NOTICE", "ATTRIBUTION.md", "README.md")) {
    $src = Join-Path $RepoRoot $doc
    if (Test-Path $src) { Copy-Item $src (Join-Path $StageDir $doc) }
}

$ZipName = "textcraft-$Version-windows-$Arch-portable.zip"
$ZipPath = Join-Path $DistDir $ZipName
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $ZipPath -CompressionLevel Optimal
Write-Host ">>> Created $ZipPath"

# 2. Windows Installer (.msi) via WiX 5 when available.
$WixExe = Get-Command wix -ErrorAction SilentlyContinue
if ($null -ne $WixExe) {
    $MsiName = "textcraft-$Version-windows-$Arch.msi"
    $MsiPath = Join-Path $DistDir $MsiName
    if (Test-Path $MsiPath) { Remove-Item -Force $MsiPath }
    $WxsPath = Join-Path $PSScriptRoot "textcraft.wxs"
    $IconPath = Join-Path $RepoRoot "assets\app-icon\textcraft.ico"
    & wix build $WxsPath `
        -arch $WixArch `
        -d "ProductVersion=$MsiVersion" `
        -d "GuiExe=$GuiExe" `
        -d "CliExe=$CliExe" `
        -d "AppIcon=$IconPath" `
        -d "LicenseMit=$(Join-Path $RepoRoot 'LICENSE-MIT')" `
        -d "LicenseApache=$(Join-Path $RepoRoot 'LICENSE-APACHE')" `
        -d "NoticeFile=$(Join-Path $RepoRoot 'NOTICE')" `
        -o $MsiPath
    if ($LASTEXITCODE -ne 0) { throw "wix build failed" }
    if (-not [string]::IsNullOrWhiteSpace($env:CRAFT_SIGN_SCRIPT) -and (Test-Path $env:CRAFT_SIGN_SCRIPT)) {
        & $env:CRAFT_SIGN_SCRIPT $MsiPath
        if ($LASTEXITCODE -ne 0) { throw "Signing MSI failed" }
    }
    Write-Host ">>> Created $MsiPath"
} else {
    Write-Warning "wix CLI not found on PATH; skipping MSI generation (portable ZIP was created)."
}
