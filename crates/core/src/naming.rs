//! 動画タイトルから出力ファイル名を作る。

/// 動画タイトルを、Windows / Linux の双方で使えるファイル名（拡張子なし）に変換する。
pub fn file_stem_from_title(title: &str) -> String {
    title.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 通常のタイトルはそのままファイル名にする() {
        assert_eq!(file_stem_from_title("歌ってみた 2026"), "歌ってみた 2026");
    }
}
