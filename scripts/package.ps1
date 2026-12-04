#Requires -Version 7
<#
.SYNOPSIS
    配布用のインストーラー版とポータブル版を作り、dist へ置く。

.DESCRIPTION
    デスクトップ版をリリースビルドし、次の2つを dist に作る（<版> は Cargo.toml の版）。

    - audio-swapper-<版>-setup.exe      インストーラー版（crates/installer）
    - audio-swapper-<版>-portable.zip   ポータブル版（展開したフォルダの横にデータを置く）

    ポータブル版は portable 機能を有効にした別のビルドで、実行ファイルの名前は同じ。
    同じ target を使い、片方をビルドしたらすぐ控えに写してから、もう片方をビルドする
    （target を分けると依存クレートまで2回ビルドすることになるため）。

    インストーラーには、本体・アンインストーラー・ライセンスを埋め込む。埋め込むファイルを
    置いたフォルダを環境変数 AUDIO_SWAPPER_PAYLOAD_DIR で渡してビルドする（crates/installer/build.rs）。

.PARAMETER SkipInstaller
    インストーラー版を作らない（ポータブル版だけ確かめるとき）。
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
$Release = Join-Path $RepoRoot 'target/release'

# 版はワークスペースの Cargo.toml の [workspace.package] から取る
$Version = (Get-Content (Join-Path $RepoRoot 'Cargo.toml') -Raw |
    Select-String '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
if (-not $Version) {
    throw 'Cargo.toml から版を読み取れませんでした。'
}
Write-Host "版: $Version"

if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force (Join-Path $Stage 'installed'), (Join-Path $Stage 'portable') | Out-Null

foreach ($variant in 'installed', 'portable') {
    Write-Host "=== $variant 版をビルドします"
    $features = if ($variant -eq 'portable') { @('--features', 'portable') } else { @() }
    cargo build --release --locked -p audio-swapper-desktop --bin audio-swapper @features
    Copy-Item (Join-Path $Release 'audio-swapper.exe') (Join-Path $Stage $variant)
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

if (-not $SkipInstaller) {
    Write-Host '=== インストーラー版をビルドします'
    # アンインストーラーを先にビルドし、本体・ライセンスと一緒に埋め込む
    cargo build --release --locked -p audio-swapper-installer --bin audio-swapper-uninstall
    $Payload = Join-Path $Stage 'payload'
    New-Item -ItemType Directory -Force $Payload | Out-Null
    Copy-Item (Join-Path $Stage 'installed/audio-swapper.exe') $Payload
    Copy-Item (Join-Path $Release 'audio-swapper-uninstall.exe') (Join-Path $Payload 'uninstall.exe')
    Copy-Item (Join-Path $RepoRoot 'LICENSE') (Join-Path $Payload 'LICENSE.txt')
    $env:AUDIO_SWAPPER_PAYLOAD_DIR = $Payload
    try {
        cargo build --release --locked -p audio-swapper-installer --bin audio-swapper-setup
    } finally {
        Remove-Item Env:AUDIO_SWAPPER_PAYLOAD_DIR
    }
    $Setup = Join-Path $Dist "audio-swapper-$Version-setup.exe"
    Copy-Item (Join-Path $Release 'audio-swapper-setup.exe') $Setup -Force
    Write-Host "インストーラー版: $Setup"
}

Remove-Item -Recurse -Force $Stage
