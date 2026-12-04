#Requires -Version 7
<#
.SYNOPSIS
    CHANGELOG.md から、指定した版の節（見出しの下から次の版の見出しの前まで）を取り出して出力する。

.DESCRIPTION
    GitHub Releases の本文に使う。末尾のリンクの定義（[0.5.0]: https://...）は含めない。
    節が見つからなければ失敗する（変更履歴を書き忘れたままリリースしないため）。

.PARAMETER Version
    版（例: 0.5.0）。先頭の v は付けても付けなくてもよい。
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string]$Version
)

$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

$Version = $Version.TrimStart('v')
$RepoRoot = Split-Path -Parent $PSScriptRoot
$lines = Get-Content (Join-Path $RepoRoot 'CHANGELOG.md') -Encoding utf8

$heading = "## [$Version]"
$start = [Array]::FindIndex($lines, [Predicate[string]] { param($l) $l.StartsWith($heading) })
if ($start -lt 0) {
    throw "CHANGELOG.md に「$heading」の節がありません。"
}
$body = foreach ($line in $lines[($start + 1)..($lines.Count - 1)]) {
    if ($line.StartsWith('## [')) { break }
    if ($line -match '^\[[^\]]+\]: https?://') { continue }
    $line
}
($body -join "`n").Trim()
