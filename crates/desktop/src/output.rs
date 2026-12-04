//! アプリのデータ（外部ツール・成果物・サムネイル・作業中のもの・キャッシュ）の置き場所。
//!
//! インストール版とポータブル版で置き場所を変える。どちらにするかはビルド時に決める
//! （`portable` 機能を有効にするとポータブル版）。
//!
//! インストール版の成果物は一時フォルダに置き、利用者はアプリからエクスプローラーやブラウザへ
//! ドラッグして使う。アプリ終了時に消さないのは、ドラッグ先のブラウザがアップロード中も
//! ファイルを読み続けるため。掃除は OS（ストレージセンサー等）に任せる。

use std::path::{Path, PathBuf};

use audio_swapper_core::binary::{APP_NAME, default_bin_dir};
use chrono::NaiveDateTime;

/// ポータブル版で、実行ファイルの横に作るデータのフォルダの名前
pub const PORTABLE_DATA_DIR: &str = "audio-swapper-data";

/// アプリのデータの置き場所。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppDirs {
    /// 外部ツール（yt-dlp・ffmpeg・deno）
    pub bin: PathBuf,
    /// 作った動画
    pub output: PathBuf,
    /// 完了画面・入力画面に出すサムネイル
    pub thumbnails: PathBuf,
    /// 作業中のもの（元動画の音声・ダウンロード中の映像・外部ツールの一時ファイル）
    pub temp: PathBuf,
    /// 外部ツールのキャッシュ（yt-dlp・deno）
    pub cache: PathBuf,
}

impl AppDirs {
    /// インストール版。外部ツールとキャッシュはアプリのデータ（`local`。Windows では
    /// `%LOCALAPPDATA%`）に、成果物・サムネイル・作業中のものは一時フォルダ（`temp`）に置く
    pub fn installed(bin: &Path, temp: &Path, local: &Path) -> Self {
        let app_temp = temp.join(APP_NAME);
        Self {
            bin: bin.to_path_buf(),
            output: app_temp.join("output"),
            thumbnails: app_temp.join("thumbnails"),
            temp: app_temp.join("work"),
            cache: local.join(APP_NAME).join("cache"),
        }
    }

    /// ポータブル版。すべてを実行ファイルのフォルダ（`exe_dir`）の横のデータのフォルダに置く
    pub fn portable(exe_dir: &Path) -> Self {
        let data = exe_dir.join(PORTABLE_DATA_DIR);
        let cache = data.join("cache");
        Self {
            bin: data.join("bin"),
            output: data.join("output"),
            thumbnails: cache.join("thumbnails"),
            temp: cache.join("tmp"),
            cache,
        }
    }

    /// このビルドの置き場所（`portable` 機能でポータブル版）。決められなければ `None`
    pub fn current() -> Option<Self> {
        if cfg!(feature = "portable") {
            let exe = std::env::current_exe().ok()?;
            Some(Self::portable(exe.parent()?))
        } else {
            Some(Self::installed(
                &default_bin_dir()?,
                &std::env::temp_dir(),
                &dirs::data_local_dir()?,
            ))
        }
    }
}

/// 出力先 `output_dir` 配下の成果物のパス。同名の成果物で上書きしないよう、作成時刻を名前に含める
pub fn timestamped_output(
    output_dir: &Path,
    stem: &str,
    extension: &str,
    at: NaiveDateTime,
) -> PathBuf {
    let timestamp = at.format("%Y%m%d-%H%M%S");
    output_dir.join(format!("{stem}_{timestamp}.{extension}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use std::path::Path;

    #[test]
    fn 成果物はタイトルとタイムスタンプを付けた名前で出力先に置く() {
        let at = NaiveDate::from_ymd_opt(2026, 12, 2)
            .unwrap()
            .and_hms_opt(15, 30, 5)
            .unwrap();

        let path = timestamped_output(Path::new("out"), "タイトル", "mkv", at);

        assert_eq!(path, Path::new("out").join("タイトル_20261202-153005.mkv"));
    }

    #[test]
    fn インストール版は外部ツールとキャッシュをアプリのデータに_成果物と作業中のものを一時フォルダに置く()
     {
        // 成果物を一時フォルダに置くのは、掃除を OS（ストレージセンサー等）に任せるため
        let dirs = AppDirs::installed(Path::new("bin"), Path::new("tmp"), Path::new("local"));

        let app_temp = Path::new("tmp").join("audio-swapper");
        assert_eq!(dirs.bin, Path::new("bin"));
        assert_eq!(dirs.output, app_temp.join("output"));
        assert_eq!(dirs.thumbnails, app_temp.join("thumbnails"));
        assert_eq!(dirs.temp, app_temp.join("work"));
        assert_eq!(
            dirs.cache,
            Path::new("local").join("audio-swapper").join("cache")
        );
    }

    #[test]
    fn ポータブル版はすべて実行ファイルの横のデータのフォルダに置く() {
        // 利用者の一時フォルダやホームに何も残さないため
        let dirs = AppDirs::portable(Path::new("app"));

        let data = Path::new("app").join("audio-swapper-data");
        assert_eq!(dirs.bin, data.join("bin"));
        assert_eq!(dirs.output, data.join("output"));
        assert_eq!(dirs.thumbnails, data.join("cache").join("thumbnails"));
        assert_eq!(dirs.temp, data.join("cache").join("tmp"));
        assert_eq!(dirs.cache, data.join("cache"));
    }

    #[test]
    fn サムネイルは成果物とは別のフォルダに置く() {
        // ドラッグして使う成果物のフォルダを散らかさないため
        for dirs in [
            AppDirs::installed(Path::new("bin"), Path::new("tmp"), Path::new("local")),
            AppDirs::portable(Path::new("app")),
        ] {
            assert_ne!(dirs.thumbnails, dirs.output);
        }
    }
}
