#Requires -Version 7
<#
.SYNOPSIS
    配布用のインストーラー版とポータブル版を作り、dist へ置く。

.DESCRIPTION
    デスクトップ版をリリースビルドし、次の2つを dist に作る（<版> は Cargo.toml の版）。

    - audio-swapper-<版>-setup.exe      インストーラー版（Inno Setup 6 が必要）
    - audio-swapper-<版>-portable.zip   ポータブル版（展開したフォルダの横にデータを置く）

    ポータブル版は portable 機能を有効にした別のビルドで、実行ファイルの名前は同じ。
    同じ target を使い、片方をビルドしたらすぐ控えに写してから、もう片方をビルドする
    （target を分けると依存クレートまで2回ビルドすることになるため）。

.PARAMETER SkipInstaller
    インストーラー版を作らない（Inno Setup が無い環境でポータブル版だけ確かめるとき）。
#>
[CmdletBinding()]
param(
    [switch]$SkipInstaller
)

$ErrorActionPreference = 'Stop'
# 出力の日本語が、呼び出し元（CI のログなど）で文字化けしないようにする
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$PSNativeCommandUseErrorActionPreference = $true

if (-not $IsWindows) {
    throw 'このスクリプトは Windows 用です。'
}

$RepoRoot = Split-Path -Parent $PSScriptRoot
$Dist = Join-Path $RepoRoot 'dist'
$Stage = Join-Path $Dist 'stage'
$ReleaseExe = Join-Path $RepoRoot 'target/release/audio-swapper.exe'

# 版はワークスペースの Cargo.toml の [workspace.package] から取る
$Version = (Get-Content (Join-Path $RepoRoot 'Cargo.toml') -Raw |
    Select-String '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
if (-not $Version) {
    throw 'Cargo.toml から版を読み取れませんでした。'
}
Write-Host "版: $Version"

function Find-Iscc {
    $command = Get-Command 'ISCC.exe' -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
    $candidates = @(
        (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe')
    )
    $found = $candidates | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
    if (-not $found) {
        throw 'Inno Setup 6 の ISCC.exe が見つかりません。winget install JRSoftware.InnoSetup でインストールするか、-SkipInstaller を指定してください。'
    }
    return $found
}

# Inno Setup が無いことに、時間のかかるビルドの後で気づかないよう、先に探す
$Iscc = if ($SkipInstaller) { $null } else { Find-Iscc }

if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force (Join-Path $Stage 'installed'), (Join-Path $Stage 'portable') | Out-Null

foreach ($variant in 'installed', 'portable') {
    Write-Host "=== $variant 版をビルドします"
    $features = if ($variant -eq 'portable') { @('--features', 'portable') } else { @() }
    cargo build --release --locked -p audio-swapper-desktop --bin audio-swapper @features
    Copy-Item $ReleaseExe (Join-Path $Stage $variant)
}

# ポータブル版: 展開すると audio-swapper-<版> フォルダの中に実行ファイルが入る形にする
# （データのフォルダが、展開先にばらばらに作られないように）
$PortableName = "audio-swapper-$Version-portable"
$PortableRoot = Join-Path $Stage $PortableName
New-Item -ItemType Directory -Force $PortableRoot | Out-Null
Copy-Item (Join-Path $Stage 'portable/audio-swapper.exe') $PortableRoot
Copy-Item (Join-Path $RepoRoot 'LICENSE') (Join-Path $PortableRoot 'LICENSE.txt')
$Zip = Join-Path $Dist "$PortableName.zip"
if (Test-Path $Zip) { Remove-Item -Force $Zip }
Compress-Archive -Path $PortableRoot -DestinationPath $Zip
Write-Host "ポータブル版: $Zip"

if ($Iscc) {
    $iss = Join-Path $RepoRoot 'packaging/windows/audio-swapper.iss'
    & $Iscc /Q "/DAppVersion=$Version" "/DSourceDir=$(Join-Path $Stage 'installed')" "/DOutputDir=$Dist" $iss
    Write-Host "インストーラー版: $(Join-Path $Dist "audio-swapper-$Version-setup.exe")"
}

Remove-Item -Recurse -Force $Stage
