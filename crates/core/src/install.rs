//! 外部バイナリ（yt-dlp / ffmpeg / ffprobe / deno）の自動取得・更新。

/// 配布元が公開するチェックサムから `file_name` の SHA-256（小文字の16進）を取り出す。
///
/// 配布元ごとに書式が異なる（`<hash>  <file>` の一覧 / ハッシュ単体 / PowerShell の
/// Get-FileHash 形式）ため、対象ファイル名を含む行、無ければ全体から 64 桁の16進を探す
pub fn expected_sha256(sums: &str, file_name: &str) -> Option<String> {
    let line = sums.lines().find(|line| {
        line.split_whitespace()
            .last()
            .is_some_and(|name| name.trim_start_matches('*') == file_name)
    })?;
    find_hash(line)
}

/// 64 桁の16進文字列を探す。
fn find_hash(text: &str) -> Option<String> {
    text.split(|c: char| !c.is_ascii_hexdigit())
        .find(|token| token.len() == 64)
        .map(str::to_ascii_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// yt-dlp の SHA2-256SUMS（実際の書式。ハッシュは実物の先頭行）
    const YTDLP_SUMS: &str = "\
8c794d80c1be71cc70108cd3e02de6288b92c8c64e961edde96ba3fed4b6f8b0  yt-dlp.exe
4796c133d800d279ccc2bc6e8408bc202fc7b4f04dfa49ce2f7a9152ad17b42a  yt-dlp_linux
";

    #[test]
    fn sha256sum形式の一覧から対象ファイルのハッシュを取り出す() {
        assert_eq!(
            expected_sha256(YTDLP_SUMS, "yt-dlp_linux").as_deref(),
            Some("4796c133d800d279ccc2bc6e8408bc202fc7b4f04dfa49ce2f7a9152ad17b42a")
        );
    }
}
