//! 動画タイトルから出力ファイル名を作る。

/// 動画タイトルを、Windows / Linux の双方で使えるファイル名（拡張子なし）に変換する。
pub fn file_stem_from_title(title: &str) -> String {
    let replaced: String = title
        .chars()
        .map(|c| if is_forbidden(c) { '_' } else { c })
        .collect();
    // Windows は末尾のピリオド・空白を含むファイル名を扱えない
    let trimmed = replaced
        .trim_start()
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty() {
        return DEFAULT_STEM.to_string();
    }
    if is_reserved_device_name(trimmed) {
        return format!("_{trimmed}");
    }
    trimmed.to_string()
}

/// タイトルからファイル名を作れなかった場合の名前
const DEFAULT_STEM: &str = "video";

/// Windows の予約デバイス名か。拡張子が付いても（`CON.mkv` 等）デバイスとして扱われるため、
/// 最初のピリオドより前の部分で判定する
fn is_reserved_device_name(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or(stem).to_ascii_uppercase();
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            base.strip_prefix(prefix)
                .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
        })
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

    #[test]
    fn 空になる場合は既定の名前にする() {
        assert_eq!(file_stem_from_title(" ... "), "video");
    }

    #[test]
    fn windowsの予約デバイス名は先頭にアンダースコアを付けて避ける() {
        // 大文字小文字を問わず、拡張子が付いても（CON.mkv 等）デバイス扱いになる
        assert_eq!(file_stem_from_title("con"), "_con");
        assert_eq!(file_stem_from_title("COM1"), "_COM1");
        assert_eq!(file_stem_from_title("NUL.backup"), "_NUL.backup");
        // 予約名を含むだけのものは対象外
        assert_eq!(file_stem_from_title("CONCERT"), "CONCERT");
    }
}
