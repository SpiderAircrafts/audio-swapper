#Requires -Version 7
<#
.SYNOPSIS
    開発用の外部バイナリ（yt-dlp / ffmpeg / ffprobe / deno）をリポジトリ内の .dev-bin へ配置する。

.DESCRIPTION
    デバッグビルドの audio-swapper は .dev-bin のみを参照する。
    各バイナリは公式配布元から取得し、配布元が公開する SHA-256 で検証する。

.PARAMETER Force
    既に配置済みのバイナリも取得し直す。
#>
[CmdletBinding()]
param(
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
# Invoke-WebRequest の進捗表示は大きなファイルで極端に遅くなるため無効化する
$ProgressPreference = 'SilentlyContinue'

if (-not $IsWindows) {
    throw 'このスクリプトは Windows 用です。Linux では scripts/setup-dev-bin.sh を使ってください。'
}
if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw '現在は x64 のみ対応しています。'
}

$RepoRoot = Split-Path -Parent $PSScriptRoot
$BinDir = Join-Path $RepoRoot '.dev-bin'
New-Item -ItemType Directory -Force -Path $BinDir | Out-Null

$WorkDir = Join-Path ([System.IO.Path]::GetTempPath()) "audio-swapper-setup-$([guid]::NewGuid())"
New-Item -ItemType Directory -Force -Path $WorkDir | Out-Null

function Get-ExpectedSha256 {
    param([string]$SumsUrl, [string]$FileName)
    $text = (Invoke-WebRequest -Uri $SumsUrl).Content
    if ($text -is [byte[]]) { $text = [System.Text.Encoding]::UTF8.GetString($text) }
    # 配布元ごとに書式が異なる（"<hash>  <file>" 形式 / Get-FileHash 形式）ため、
    # 対象ファイル名を含む行、または単一ハッシュのみのファイルから 64 桁の16進を抜き出す
    $lines = $text -split "`r?`n"
    $matched = $lines | Where-Object { $_ -match "\s\*?$([regex]::Escape($FileName))$" }
    $source = if ($matched) { $matched -join "`n" } else { $text }
    $hashes = [regex]::Matches($source, '\b[0-9a-fA-F]{64}\b') | ForEach-Object { $_.Value.ToLowerInvariant() } | Select-Object -Unique
    if (@($hashes).Count -ne 1) {
        throw "チェックサムを特定できませんでした: $SumsUrl ($FileName)"
    }
    return @($hashes)[0]
}

function Get-VerifiedFile {
    param([string]$Url, [string]$SumsUrl, [string]$FileName)
    $dest = Join-Path $WorkDir $FileName
    Write-Host "  ダウンロード: $Url"
    Invoke-WebRequest -Uri $Url -OutFile $dest
    $expected = Get-ExpectedSha256 -SumsUrl $SumsUrl -FileName $FileName
    $actual = (Get-FileHash -Algorithm SHA256 -Path $dest).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
        throw "SHA-256 が一致しません: $FileName (expected $expected, actual $actual)"
    }
    Write-Host "  SHA-256 検証OK: $actual"
    return $dest
}

function Test-Installed {
    param([string[]]$Names)
    if ($Force) { return $false }
    foreach ($n in $Names) {
        if (-not (Test-Path (Join-Path $BinDir $n))) { return $false }
    }
    return $true
}

try {
    # --- yt-dlp ---
    # stable は「古くなりがちでサイト側の変更で壊れやすい」と公式が明記しており、
    # 一般利用者向けには nightly が推奨されているため nightly を使う
    if (Test-Installed 'yt-dlp.exe') {
        Write-Host 'yt-dlp: 配置済みのためスキップ（-Force で再取得）'
    } else {
        Write-Host 'yt-dlp (nightly):'
        $base = 'https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/latest/download'
        $file = Get-VerifiedFile -Url "$base/yt-dlp.exe" -SumsUrl "$base/SHA2-256SUMS" -FileName 'yt-dlp.exe'
        Copy-Item $file (Join-Path $BinDir 'yt-dlp.exe') -Force
    }

    # --- ffmpeg / ffprobe ---
    # yt-dlp 公式が推奨する yt-dlp/FFmpeg-Builds を使う。latest には master ビルドのみが置かれる
    if (Test-Installed 'ffmpeg.exe', 'ffprobe.exe') {
        Write-Host 'ffmpeg: 配置済みのためスキップ（-Force で再取得）'
    } else {
        Write-Host 'ffmpeg (yt-dlp/FFmpeg-Builds master-latest, GPL):'
        $base = 'https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest'
        $name = 'ffmpeg-master-latest-win64-gpl.zip'
        $zip = Get-VerifiedFile -Url "$base/$name" -SumsUrl "$base/checksums.sha256" -FileName $name
        $extract = Join-Path $WorkDir 'ffmpeg'
        Expand-Archive -Path $zip -DestinationPath $extract -Force
        foreach ($exe in 'ffmpeg.exe', 'ffprobe.exe') {
            $found = Get-ChildItem -Path $extract -Recurse -Filter $exe | Select-Object -First 1
            if (-not $found) { throw "アーカイブ内に $exe が見つかりません" }
            Copy-Item $found.FullName (Join-Path $BinDir $exe) -Force
        }
    }

    # --- deno ---
    # yt-dlp の YouTube 完全対応（yt-dlp-ejs）に JS ランタイムが必要。yt-dlp 公式の推奨は deno
    if (Test-Installed 'deno.exe') {
        Write-Host 'deno: 配置済みのためスキップ（-Force で再取得）'
    } else {
        Write-Host 'deno:'
        $base = 'https://github.com/denoland/deno/releases/latest/download'
        $name = 'deno-x86_64-pc-windows-msvc.zip'
        $zip = Get-VerifiedFile -Url "$base/$name" -SumsUrl "$base/$name.sha256sum" -FileName $name
        $extract = Join-Path $WorkDir 'deno'
        Expand-Archive -Path $zip -DestinationPath $extract -Force
        Copy-Item (Join-Path $extract 'deno.exe') (Join-Path $BinDir 'deno.exe') -Force
    }
}
finally {
    Remove-Item -Recurse -Force -Path $WorkDir -ErrorAction SilentlyContinue
}

Write-Host ''
Write-Host "配置先: $BinDir"
& (Join-Path $BinDir 'yt-dlp.exe') --version | ForEach-Object { Write-Host "  yt-dlp  $_" }
& (Join-Path $BinDir 'ffmpeg.exe') -hide_banner -version | Select-Object -First 1 | ForEach-Object { Write-Host "  $_" }
& (Join-Path $BinDir 'deno.exe') --version | Select-Object -First 1 | ForEach-Object { Write-Host "  $_" }
