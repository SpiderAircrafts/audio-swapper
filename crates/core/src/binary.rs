//! 外部バイナリ（yt-dlp / ffmpeg / ffprobe / deno）の配置場所の管理。

use std::env::consts::EXE_SUFFIX;
use std::path::{Path, PathBuf};

/// アプリ名。データディレクトリ名などに使う。
pub const APP_NAME: &str = "audio-swapper";

/// 外部バイナリの既定の配置先。
///
/// - デバッグビルド: リポジトリ直下の `.dev-bin`（`scripts/setup-dev-bin.*` で用意する）
/// - リリースビルド: [`release_bin_dir`]
pub fn default_bin_dir() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        Some(dev_bin_dir())
    } else {
        release_bin_dir()
    }
}

/// リリースビルドでの配置先（Windows: `%LOCALAPPDATA%\audio-swapper\bin`、
/// Linux: `~/.local/share/audio-swapper/bin`）。OS からホームディレクトリ等を取得できなければ `None`。
pub fn release_bin_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join(APP_NAME).join("bin"))
}

fn dev_bin_dir() -> PathBuf {
    // CARGO_MANIFEST_DIR は crates/core を指すため、2階層上がリポジトリ直下
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/core はリポジトリ直下から2階層下にある")
        .join(".dev-bin")
}

/// アプリが利用する外部バイナリ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    YtDlp,
    Ffmpeg,
    Ffprobe,
    /// yt-dlp が YouTube の JS チャレンジ（yt-dlp-ejs）を解くための JS ランタイム
    Deno,
}

impl Tool {
    pub const ALL: [Tool; 4] = [Tool::YtDlp, Tool::Ffmpeg, Tool::Ffprobe, Tool::Deno];

    /// 実行ファイル名（Windows では `.exe` 付き）
    pub fn file_name(self) -> String {
        format!("{}{EXE_SUFFIX}", self.file_stem())
    }

    fn file_stem(self) -> &'static str {
        match self {
            Tool::YtDlp => "yt-dlp",
            Tool::Ffmpeg => "ffmpeg",
            Tool::Ffprobe => "ffprobe",
            Tool::Deno => "deno",
        }
    }
}

impl std::fmt::Display for Tool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.file_stem())
    }
}

/// 一つのディレクトリに揃えて配置された外部バイナリ群。
///
/// 環境変数や PATH は参照しない。利用者の環境に残る古いバイナリや設定による
/// 誤作動を避けるため、配置場所は呼び出し側が明示的に渡す。
#[derive(Debug, Clone)]
pub struct Toolset {
    dir: PathBuf,
    /// 外部ツールに使わせる一時フォルダ（`None` なら OS の一時フォルダ）
    temp: Option<PathBuf>,
    /// 外部ツールに使わせるキャッシュの置き場所（`None` ならツールの既定）
    cache: Option<PathBuf>,
}

impl Toolset {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            temp: None,
            cache: None,
        }
    }

    /// 外部ツールの一時ファイルとキャッシュの置き場所を指定する。
    /// 利用者の一時フォルダやホーム（yt-dlp・deno の既定のキャッシュ）に残さないため
    pub fn with_work_dirs(mut self, temp: impl Into<PathBuf>, cache: impl Into<PathBuf>) -> Self {
        self.temp = Some(temp.into());
        self.cache = Some(cache.into());
        self
    }

    /// 一時ファイルの置き場所。指定が無ければ OS の一時フォルダ
    pub fn temp_dir(&self) -> PathBuf {
        self.temp.clone().unwrap_or_else(std::env::temp_dir)
    }

    /// キャッシュの置き場所。指定が無ければ `None`（各ツールの既定）
    pub fn cache_dir(&self) -> Option<&Path> {
        self.cache.as_deref()
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn path(&self, tool: Tool) -> PathBuf {
        self.dir.join(tool.file_name())
    }

    /// 配置されていないツールを `Tool::ALL` の順で返す。
    pub fn missing(&self) -> Vec<Tool> {
        Tool::ALL
            .into_iter()
            .filter(|&tool| !self.path(tool).is_file())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env::consts::EXE_SUFFIX;

    #[test]
    fn 各ツールのパスは指定ディレクトリ直下の実行ファイルになる() {
        let tools = Toolset::new("bin");

        assert_eq!(
            tools.path(Tool::YtDlp),
            Path::new("bin").join(format!("yt-dlp{EXE_SUFFIX}"))
        );
        assert_eq!(
            tools.path(Tool::Ffmpeg),
            Path::new("bin").join(format!("ffmpeg{EXE_SUFFIX}"))
        );
        assert_eq!(
            tools.path(Tool::Ffprobe),
            Path::new("bin").join(format!("ffprobe{EXE_SUFFIX}"))
        );
        assert_eq!(
            tools.path(Tool::Deno),
            Path::new("bin").join(format!("deno{EXE_SUFFIX}"))
        );
    }

    fn touch(path: &Path) {
        std::fs::write(path, b"").unwrap();
    }

    #[test]
    fn 全ツールが揃っていれば不足は無い() {
        let dir = tempfile::tempdir().unwrap();
        let tools = Toolset::new(dir.path());
        for tool in Tool::ALL {
            touch(&tools.path(tool));
        }

        assert_eq!(tools.missing(), vec![]);
    }

    #[test]
    fn 欠けているツールを列挙する() {
        let dir = tempfile::tempdir().unwrap();
        let tools = Toolset::new(dir.path());
        touch(&tools.path(Tool::YtDlp));
        touch(&tools.path(Tool::Ffprobe));

        assert_eq!(tools.missing(), vec![Tool::Ffmpeg, Tool::Deno]);
    }

    #[test]
    #[cfg(debug_assertions)]
    fn デバッグビルドの既定配置先はリポジトリ直下の_dev_bin() {
        let dir = default_bin_dir().unwrap();

        assert_eq!(dir.file_name().unwrap(), ".dev-bin");
        // リポジトリ直下（Workspace ルート）であること
        assert!(dir.parent().unwrap().join("Cargo.lock").is_file());
    }

    #[test]
    fn リリースビルドの配置先はosのアプリデータディレクトリ配下() {
        let dir = release_bin_dir().unwrap();

        assert!(dir.starts_with(dirs::data_local_dir().unwrap()));
        assert!(dir.ends_with(Path::new("audio-swapper").join("bin")));
    }

    #[test]
    fn 作業用の置き場所を指定しなければ一時フォルダはosのものを使いキャッシュは決めない() {
        let tools = Toolset::new("bin");

        assert_eq!(tools.temp_dir(), std::env::temp_dir());
        assert_eq!(tools.cache_dir(), None);
    }

    #[test]
    fn 作業用の置き場所を指定すると外部ツールの一時ファイルとキャッシュをそこに置く() {
        // ポータブル版では、利用者の一時フォルダやホームに何も残さないため
        let tools = Toolset::new("bin").with_work_dirs("data/cache/tmp", "data/cache");

        assert_eq!(tools.temp_dir(), Path::new("data/cache/tmp"));
        assert_eq!(tools.cache_dir(), Some(Path::new("data/cache")));
    }
}
