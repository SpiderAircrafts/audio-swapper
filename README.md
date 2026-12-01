# audio-swapper

YouTube 上の動画の映像はそのままに、音声だけを手元の音源（DAW で書き出したミックスなど）に差し替えた動画ファイルを作るツールです。

元動画の URL と音声ファイルを指定するだけで、YouTube から取得できる最高画質の映像を選び、再アップロードに適した形式で書き出します。

> [!NOTE]
> 現在はコマンドライン版（CLI）のみです。Web 版（ブラウザ UI）と Windows デスクトップ版を開発予定です。

## 特長

- **映像は無劣化**：YouTube の映像ストリームを再エンコードせずにそのまま使います（`.mkv`）。
- **最高画質の自動選定**：解像度 → HDR → コーデック（AV1 > VP9 > H.264）→ フレームレートの順に優先して選びます。HDR 映像も色情報を保ったまま扱えます。
- **音声は 48kHz / 24bit リニア PCM**：音声は映像の長さちょうどに揃えます（短ければ末尾を無音で補い、長ければ切り捨てます）。
- **YouTube に合わせた音量調整**：YouTube の再生音量の目安（-14 LUFS）より大きい音声は下げます。小さい音声は持ち上げません。リミッターは使わないため、ダイナミクスは変わりません。浮動小数点 WAV の 0dBFS 超えによる音割れも防ぎます。
- **1440p アップスケール（任意）**：1080p 以下の映像を 1440p へ拡大し、YouTube 側で高画質コーデック（VP9 / AV1）が使われやすくします（DNxHR / `.mov`）。
- **外部ツールは自動で用意**：yt-dlp / ffmpeg / deno を初回実行時に公式配布元から取得し、以降も自動で更新します。

## 動作環境

- Windows 10 / 11（x64）
- Linux（x64）

macOS には対応していません（ffmpeg の配布元が macOS 向けを提供していないため）。

## 使い方

```sh
audio-swapper-cli <YouTube の URL> <音声ファイル> [オプション]
```

例：

```sh
audio-swapper-cli "https://www.youtube.com/watch?v=xxxxxxxxxxx" mix.wav
```

カレントディレクトリに `<動画タイトル>.mkv` が作られます。

| オプション | 説明 |
|---|---|
| `-o, --output <パス>` | 出力先。ファイルを指定した場合、拡張子は出力形式（`.mkv` / `.mov`）に置き換えます。既存のディレクトリを指定した場合は、その中に動画タイトル名で出力します |
| `--upscale` | 短辺が 1440 未満の映像を 1440p へアップスケールします |
| `--no-normalize` | 音量調整（-14 LUFS への引き下げ）を行いません |

同名のファイルがある場合は上書きします。

### 出力形式

| 条件 | 映像 | 音声 | 形式 |
|---|---|---|---|
| 通常 | 元の映像をそのままコピー | 48kHz / 24bit PCM | `.mkv` |
| `--upscale` かつ短辺 1440 未満 | 1440p へ拡大し DNxHR HQ（10bit の元映像は HQX）で再エンコード | 48kHz / 24bit PCM | `.mov` |

`--upscale` の出力はファイルサイズが非常に大きくなります（目安：1440p・30fps で 1 分あたり約 2GB。フレームレートにほぼ比例します）。

### 音声ファイルについて

推奨は **48kHz / 24bit のリニア PCM WAV** です。それ以外の音声も受け付けますが、次の場合は警告を表示します（処理は続行します）。

- 非可逆圧縮（MP3、AAC など）：失われた音質は変換しても戻りません
- 48kHz 以外：48kHz へ変換します
- 24bit 未満：24bit へ変換しますが、失われた階調は戻りません
- 浮動小数点 PCM：音量調整で 0dBFS 超えの音割れを防ぎます（`--no-normalize` 指定時は音割れする恐れがあります）

FLAC など可逆圧縮の 48kHz / 24bit 音源は、WAV と同じく警告なしで使えます。

## 外部ツール

次のツールを実行時に自動で取得し、OS のアプリデータ用ディレクトリに配置します。アプリ本体には同梱していません。

| ツール | 用途 | 取得元 | ライセンス |
|---|---|---|---|
| [yt-dlp](https://github.com/yt-dlp/yt-dlp)（nightly） | 動画情報の取得・映像のダウンロード | yt-dlp 公式 | Unlicense |
| [ffmpeg / ffprobe](https://github.com/yt-dlp/FFmpeg-Builds) | 解析・音量測定・結合 | yt-dlp/FFmpeg-Builds（GPL ビルド） | GPL |
| [deno](https://github.com/denoland/deno) | yt-dlp が YouTube に対応するための JavaScript ランタイム | deno 公式 | MIT |

- 配置先：Windows は `%LOCALAPPDATA%\audio-swapper\bin`、Linux は `~/.local/share/audio-swapper/bin`
- 取得した配布物は、配布元が公開する SHA-256 で検証します。一致しない場合は配置しません。
- 毎回の実行時に yt-dlp の更新を確認し、更新があれば取得し直します（YouTube の仕様変更に追従するため）。そのときに限り ffmpeg / deno の更新も確認します。
- オフラインなどで更新を確認できない場合は、配置済みの版で続行します。

利用者の環境にインストール済みの yt-dlp / ffmpeg や、yt-dlp の設定ファイルは使いません（環境による挙動の違いを避けるため）。

## 既知の制約

- 一時ディレクトリ（環境変数 `TEMP`）の**末尾のフォルダ名**に日本語などの非 ASCII 文字が含まれると、yt-dlp が起動できません（yt-dlp の実行ファイルを構成する PyInstaller の制約です）。通常の環境では末尾が `Temp` のため、ユーザー名が日本語でも問題ありません。
- 映像のみのストリームが取得できない場合（ライブ配信中など）は、映像・音声一体型のストリームを使います。この場合は低画質（360p など）になることが多いため、警告を表示します。

## 利用にあたって

本ツールは、権利者として、または権利者の許諾を得て扱う動画に使用してください。YouTube の利用規約と、各コンテンツの権利に従うのは利用者の責任です。

## 開発

### 構成

Cargo Workspace で構成しています。

| クレート | 役割 |
|---|---|
| `crates/core` | 外部ツールの取得・実行、映像の選定、尺の調整、音量測定、結合など、すべての処理の本体 |
| `crates/cli` | コマンドライン版 |

### 開発環境の準備

1. Rust（stable）をインストールします。
2. 開発用の外部ツールをリポジトリ内の `.dev-bin` に用意します。デバッグビルドはここだけを参照します。

   ```powershell
   # Windows（PowerShell 7）
   ./scripts/setup-dev-bin.ps1
   ```

   ```sh
   # Linux
   ./scripts/setup-dev-bin.sh
   ```

   スクリプトを使わなくても、デバッグビルドの CLI を一度実行すれば `.dev-bin` に自動で取得されます。スクリプトは、アプリ側の自動取得が動かない場合でも開発環境を用意できるように残しています。

3. コミット前に `cargo fmt` / `cargo clippy` を検査する git フックを有効にします。

   ```sh
   git config core.hooksPath scripts/hooks
   ```

### テスト

```sh
cargo test
```

実際の ffmpeg / ffprobe を使う結合テストは、時間がかかるため通常は実行しません（`#[ignore]`）。`.dev-bin` を用意したうえで、次のように明示的に実行します。

```sh
cargo test -p audio-swapper-core --test ffmpeg -- --ignored
```

実際の YouTube にアクセスするテストはありません。YouTube を使った確認は CLI で手動で行います。

### 実行

```sh
cargo run -p audio-swapper-cli -- "https://www.youtube.com/watch?v=xxxxxxxxxxx" mix.wav
```

デバッグビルドの外部ツールは `.dev-bin`、リリースビルドは OS のアプリデータ用ディレクトリを使います。
