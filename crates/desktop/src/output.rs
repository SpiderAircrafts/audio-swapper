//! 成果物の出力先。
//!
//! 成果物は一時フォルダに置き、利用者はアプリからエクスプローラーやブラウザへドラッグして使う。
//! アプリ終了時に消さないのは、ドラッグ先のブラウザがアップロード中もファイルを読み続けるため。
//! 掃除は OS（ストレージセンサー等）に任せる。

use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;

/// 成果物を置くフォルダ（`temp_dir` は通常 `std::env::temp_dir()`）。
pub fn output_dir(temp_dir: &Path) -> PathBuf {
    temp_dir.join("audio-swapper").join("output")
}

/// 完了画面に表示するサムネイル画像を置くフォルダ。
/// 成果物と分けるのは、ドラッグして使う成果物のフォルダを散らかさないため
pub fn thumbnail_dir(temp_dir: &Path) -> PathBuf {
    temp_dir.join("audio-swapper").join("thumbnails")
}

/// `temp_dir`（通常は `std::env::temp_dir()`）配下の出力パス。
/// 同名の成果物で上書きしないよう、作成時刻を名前に含める
pub fn timestamped_output(
    temp_dir: &Path,
    stem: &str,
    extension: &str,
    at: NaiveDateTime,
) -> PathBuf {
    let timestamp = at.format("%Y%m%d-%H%M%S");
    output_dir(temp_dir).join(format!("{stem}_{timestamp}.{extension}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use std::path::Path;

    #[test]
    fn 一時フォルダ配下にタイトルとタイムスタンプを付けた名前で出力する() {
        let at = NaiveDate::from_ymd_opt(2026, 12, 2)
            .unwrap()
            .and_hms_opt(15, 30, 5)
            .unwrap();

        let path = timestamped_output(Path::new("tmp"), "タイトル", "mkv", at);

        assert_eq!(
            path,
            Path::new("tmp")
                .join("audio-swapper")
                .join("output")
                .join("タイトル_20261202-153005.mkv")
        );
    }

    #[test]
    fn サムネイルは成果物とは別のフォルダに置く() {
        let temp = Path::new("tmp");

        assert_ne!(thumbnail_dir(temp), output_dir(temp));
        assert!(thumbnail_dir(temp).starts_with(temp.join("audio-swapper")));
    }
}
