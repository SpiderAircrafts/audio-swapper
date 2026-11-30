#!/bin/sh
# 開発用の外部バイナリ（yt-dlp / ffmpeg / ffprobe / deno）をリポジトリ内の .dev-bin へ配置する。
#
# デバッグビルドの audio-swapper は .dev-bin のみを参照する。
# 各バイナリは公式配布元から取得し、配布元が公開する SHA-256 で検証する。
#
# 使い方: scripts/setup-dev-bin.sh [--force]
#   --force  既に配置済みのバイナリも取得し直す
#
# 必要なコマンド: curl, sha256sum, tar (xz 対応), unzip
set -eu

FORCE=0
for arg in "$@"; do
    case "$arg" in
        --force) FORCE=1 ;;
        *) echo "不明な引数: $arg" >&2; exit 2 ;;
    esac
done

case "$(uname -s)" in
    Linux) ;;
    *) echo "このスクリプトは Linux 用です。Windows では scripts/setup-dev-bin.ps1 を使ってください。" >&2; exit 1 ;;
esac
case "$(uname -m)" in
    x86_64) ;;
    *) echo "現在は x86_64 のみ対応しています。" >&2; exit 1 ;;
esac

for cmd in curl sha256sum tar unzip; do
    command -v "$cmd" >/dev/null 2>&1 || { echo "$cmd が見つかりません" >&2; exit 1; }
done

REPO_ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
BIN_DIR="$REPO_ROOT/.dev-bin"
mkdir -p "$BIN_DIR"

WORK_DIR=$(mktemp -d)
trap 'rm -rf "$WORK_DIR"' EXIT INT TERM

# 配布元ごとに書式が異なる（"<hash>  <file>" 形式 / 単一ハッシュのみ）ため、
# 対象ファイル名を含む行、なければファイル全体から 64 桁の16進を抜き出す
expected_sha256() {
    sums_url=$1
    file_name=$2
    sums=$(curl -fsSL "$sums_url")
    line=$(printf '%s\n' "$sums" | grep -E "[[:space:]]\*?$file_name\$" || true)
    [ -n "$line" ] || line=$sums
    hashes=$(printf '%s\n' "$line" | grep -oE '\b[0-9a-fA-F]{64}\b' | tr 'A-F' 'a-f' | sort -u)
    if [ "$(printf '%s\n' "$hashes" | grep -c .)" -ne 1 ]; then
        echo "チェックサムを特定できませんでした: $sums_url ($file_name)" >&2
        exit 1
    fi
    printf '%s' "$hashes"
}

fetch_verified() {
    url=$1
    sums_url=$2
    file_name=$3
    dest="$WORK_DIR/$file_name"
    echo "  ダウンロード: $url" >&2
    curl -fsSL -o "$dest" "$url"
    expected=$(expected_sha256 "$sums_url" "$file_name")
    actual=$(sha256sum "$dest" | cut -d' ' -f1)
    if [ "$actual" != "$expected" ]; then
        echo "SHA-256 が一致しません: $file_name (expected $expected, actual $actual)" >&2
        exit 1
    fi
    echo "  SHA-256 検証OK: $actual" >&2
    printf '%s' "$dest"
}

installed() {
    [ "$FORCE" -eq 0 ] || return 1
    for name in "$@"; do
        [ -x "$BIN_DIR/$name" ] || return 1
    done
    return 0
}

# --- yt-dlp ---
# stable は「古くなりがちでサイト側の変更で壊れやすい」と公式が明記しており、
# 一般利用者向けには nightly が推奨されているため nightly を使う。
# Python 不要の単体実行ファイル yt-dlp_linux を yt-dlp という名前で配置する
if installed yt-dlp; then
    echo "yt-dlp: 配置済みのためスキップ（--force で再取得）"
else
    echo "yt-dlp (nightly):"
    base=https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/latest/download
    file=$(fetch_verified "$base/yt-dlp_linux" "$base/SHA2-256SUMS" yt-dlp_linux)
    install -m 755 "$file" "$BIN_DIR/yt-dlp"
fi

# --- ffmpeg / ffprobe ---
# yt-dlp 公式が推奨する yt-dlp/FFmpeg-Builds を使う。latest には master ビルドのみが置かれる
if installed ffmpeg ffprobe; then
    echo "ffmpeg: 配置済みのためスキップ（--force で再取得）"
else
    echo "ffmpeg (yt-dlp/FFmpeg-Builds master-latest, GPL):"
    base=https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest
    name=ffmpeg-master-latest-linux64-gpl.tar.xz
    archive=$(fetch_verified "$base/$name" "$base/checksums.sha256" "$name")
    mkdir -p "$WORK_DIR/ffmpeg"
    tar -xJf "$archive" -C "$WORK_DIR/ffmpeg"
    for exe in ffmpeg ffprobe; do
        found=$(find "$WORK_DIR/ffmpeg" -type f -name "$exe" | head -n 1)
        [ -n "$found" ] || { echo "アーカイブ内に $exe が見つかりません" >&2; exit 1; }
        install -m 755 "$found" "$BIN_DIR/$exe"
    done
fi

# --- deno ---
# yt-dlp の YouTube 完全対応（yt-dlp-ejs）に JS ランタイムが必要。yt-dlp 公式の推奨は deno
if installed deno; then
    echo "deno: 配置済みのためスキップ（--force で再取得）"
else
    echo "deno:"
    base=https://github.com/denoland/deno/releases/latest/download
    name=deno-x86_64-unknown-linux-gnu.zip
    archive=$(fetch_verified "$base/$name" "$base/$name.sha256sum" "$name")
    unzip -q -o "$archive" -d "$WORK_DIR/deno"
    install -m 755 "$WORK_DIR/deno/deno" "$BIN_DIR/deno"
fi

echo ""
echo "配置先: $BIN_DIR"
echo "  yt-dlp  $("$BIN_DIR/yt-dlp" --version)"
echo "  $("$BIN_DIR/ffmpeg" -hide_banner -version | head -n 1)"
echo "  $("$BIN_DIR/deno" --version | head -n 1)"
