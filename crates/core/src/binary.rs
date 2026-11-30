//! 外部バイナリ（yt-dlp / ffmpeg / ffprobe / deno）の配置場所の管理。

use std::env::consts::EXE_SUFFIX;
use std::path::PathBuf;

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

    fn file_stem(self) -> &'static str {
        match self {
            Tool::YtDlp => "yt-dlp",
            Tool::Ffmpeg => "ffmpeg",
            Tool::Ffprobe => "ffprobe",
            Tool::Deno => "deno",
        }
    }
}

/// 一つのディレクトリに揃えて配置された外部バイナリ群。
///
/// 環境変数や PATH は参照しない。利用者の環境に残る古いバイナリや設定による
/// 誤作動を避けるため、配置場所は呼び出し側が明示的に渡す。
#[derive(Debug, Clone)]
pub struct Toolset {
    dir: PathBuf,
}

impl Toolset {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    pub fn path(&self, tool: Tool) -> PathBuf {
        self.dir.join(format!("{}{EXE_SUFFIX}", tool.file_stem()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env::consts::EXE_SUFFIX;
    use std::path::Path;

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
}
