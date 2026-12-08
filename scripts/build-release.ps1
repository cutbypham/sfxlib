param(
    [string]$Version
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    if (-not $Version) {
        $cargoToml = Get-Content "Cargo.toml" -Raw
        if ($cargoToml -match 'version\s*=\s*"([^"]+)"') {
            $Version = $Matches[1]
        } else {
            $Version = "0.1.0"
        }
    }

    Write-Host "Building sfxlib v$Version (release)..." -ForegroundColor Cyan
    $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
    cargo build --release

    $distDir = Join-Path $RepoRoot "dist"
    New-Item -ItemType Directory -Force -Path $distDir | Out-Null

    # 1. Portable ZIP
    $stageDir = Join-Path $distDir "sfxlib-v$Version-windows-x64-portable"
    if (Test-Path $stageDir) { Remove-Item -Recurse -Force $stageDir }
    New-Item -ItemType Directory -Force -Path (Join-Path $stageDir "models") | Out-Null

    Copy-Item "target\release\sfxlib.exe" $stageDir
    Copy-Item "models\UVR_MDXNET_Main.onnx" (Join-Path $stageDir "models")
    Copy-Item "README.md" $stageDir

    $zipPath = Join-Path $distDir "sfxlib-v$Version-windows-x64-portable.zip"
    if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
    Compress-Archive -Path "$stageDir\*" -DestinationPath $zipPath -CompressionLevel Optimal
    Remove-Item -Recurse -Force $stageDir
    Write-Host "Created portable zip: $zipPath" -ForegroundColor Green

    # 2. Inno Setup Installer (.exe)
    $iscc = Get-Command iscc -ErrorAction SilentlyContinue
    if (-not $iscc) {
        $defaultIscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
        if (Test-Path $defaultIscc) {
            $iscc = $defaultIscc
        } else {
            $localIscc = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
            if (Test-Path $localIscc) { $iscc = $localIscc }
        }
    } else {
        $iscc = $iscc.Source
    }

    if ($iscc) {
        & $iscc "/DAppVersion=$Version" "installer\sfxlib.iss"
        Write-Host "Created installer: dist\sfxlib-v$Version-windows-x64-setup.exe" -ForegroundColor Green
    } else {
        Write-Warning "Inno Setup (ISCC.exe) not found. Skipping setup.exe. Install with: winget install JRSoftware.InnoSetup"
    }
} finally {
    Pop-Location
}
