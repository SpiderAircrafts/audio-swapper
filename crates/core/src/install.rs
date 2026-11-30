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
    });
    match line {
        Some(line) => hashes_in(line).next(),
        // 対象ファイル名を含まない書式は、ハッシュが1つだけの場合に限りそれを採る。
        // 複数あるのにファイル名で特定できない場合は、別ファイルのハッシュを誤用しないよう諦める
        None => {
            let mut hashes = hashes_in(sums);
            let first = hashes.next();
            if hashes.next().is_some() { None } else { first }
        }
    }
}

/// 64 桁の16進文字列を小文字で列挙する。
fn hashes_in(text: &str) -> impl Iterator<Item = String> {
    text.split(|c: char| !c.is_ascii_hexdigit())
        .filter(|token| token.len() == 64)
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

    #[test]
    fn ハッシュ単体のファイルはそのハッシュを小文字で返す() {
        // deno の Windows 版の .sha256sum は PowerShell の Get-FileHash 形式（大文字、ビルド環境のパス付き）
        let deno_sums = "Algorithm : SHA256\r\n\
Hash      : CBA84B26E0DF5AE7F74FC66B86A95B866872A86292EBD84FA1E959927EDD93BF\r\n\
Path      : C:\\a\\deno\\deno\\target\\release\\deno-x86_64-pc-windows-msvc.zip\r\n";

        assert_eq!(
            expected_sha256(deno_sums, "deno-x86_64-pc-windows-msvc.zip").as_deref(),
            Some("cba84b26e0df5ae7f74fc66b86a95b866872a86292ebd84fa1e959927edd93bf")
        );
    }

    #[test]
    fn 対象ファイルのハッシュが無ければnoneを返す() {
        assert_eq!(expected_sha256(YTDLP_SUMS, "yt-dlp_macos"), None);
    }
}
