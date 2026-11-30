//! 動画タイトルから出力ファイル名を作る。

/// 動画タイトルを、Windows / Linux の双方で使えるファイル名（拡張子なし）に変換する。
pub fn file_stem_from_title(title: &str) -> String {
    let replaced: String = title
        .chars()
        .map(|c| if is_forbidden(c) { '_' } else { c })
        .collect();
    // Windows は末尾のピリオド・空白を含むファイル名を扱えない
    replaced
        .trim_start()
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string()
}

/// Windows のファイル名に使えない文字（Linux で使えない `/` と NUL を含む）
fn is_forbidden(c: char) -> bool {
    matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 通常のタイトルはそのままファイル名にする() {
        assert_eq!(file_stem_from_title("歌ってみた 2026"), "歌ってみた 2026");
    }

    #[test]
    fn ファイル名に使えない文字はアンダースコアに置き換える() {
        assert_eq!(
            file_stem_from_title(r#"A/B\C:D*E?F"G<H>I|J"#),
            "A_B_C_D_E_F_G_H_I_J"
        );
    }

    #[test]
    fn 制御文字はアンダースコアに置き換える() {
        assert_eq!(file_stem_from_title("A\tB\nC"), "A_B_C");
    }

    #[test]
    fn 前後の空白と末尾のピリオドを取り除く() {
        // Windows は末尾のピリオド・空白を含むファイル名を扱えない
        assert_eq!(file_stem_from_title("  Live ver. . "), "Live ver");
    }
}
