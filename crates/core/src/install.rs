//! 外部バイナリ（yt-dlp / ffmpeg / ffprobe / deno）の自動取得・更新。

pub mod extract;
pub mod http;
#[cfg(test)]
mod test_support;
pub mod update;

/// 取得単位。ffmpeg と ffprobe は同じアーカイブで配布されるため1つにまとめる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Package {
    YtDlp,
    /// ffmpeg と ffprobe
    Ffmpeg,
    Deno,
}

impl std::fmt::Display for Package {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Package::YtDlp => "yt-dlp",
            Package::Ffmpeg => "ffmpeg",
            Package::Deno => "deno",
        })
    }
}

/// 配布物の形式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
    /// 実行ファイル単体
    Executable,
    Zip,
    TarXz,
}

/// 1つの配布物の取得元。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub url: String,
    /// 配布元が公開するチェックサムの URL
    pub sums_url: String,
    /// 配布物のファイル名（チェックサム一覧から該当行を探すのに使う）
    pub file_name: String,
    pub kind: AssetKind,
}

/// プラットフォームごとの配布物の取得元。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAssets {
    ytdlp: Asset,
    ffmpeg: Asset,
    deno: Asset,
}

/// yt-dlp は公式が一般利用者向けに推奨する nightly チャンネルを使う
/// （stable は古くなりがちでサイト側の変更で壊れやすいと公式が明記している）
const YTDLP_BASE: &str = "https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/latest/download";
/// ffmpeg は yt-dlp 公式が推奨する yt-dlp/FFmpeg-Builds（latest は master ビルドのみ）
const FFMPEG_BASE: &str = "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest";
const DENO_BASE: &str = "https://github.com/denoland/deno/releases/latest/download";

impl ReleaseAssets {
    /// `os` / `arch` は `std::env::consts::OS` / `ARCH` の値。未対応なら `None`
    pub fn for_platform(os: &str, arch: &str) -> Option<Self> {
        let (ytdlp, ffmpeg, ffmpeg_kind, deno) = match (os, arch) {
            ("windows", "x86_64") => (
                "yt-dlp.exe",
                "ffmpeg-master-latest-win64-gpl.zip",
                AssetKind::Zip,
                "deno-x86_64-pc-windows-msvc.zip",
            ),
            ("linux", "x86_64") => (
                // Python 不要の単体実行ファイル（yt-dlp は Python の zipapp）
                "yt-dlp_linux",
                "ffmpeg-master-latest-linux64-gpl.tar.xz",
                AssetKind::TarXz,
                "deno-x86_64-unknown-linux-gnu.zip",
            ),
            // macOS は yt-dlp/FFmpeg-Builds が配布していないため未対応
            _ => return None,
        };
        Some(Self {
            ytdlp: Asset {
                url: format!("{YTDLP_BASE}/{ytdlp}"),
                sums_url: format!("{YTDLP_BASE}/SHA2-256SUMS"),
                file_name: ytdlp.into(),
                kind: AssetKind::Executable,
            },
            ffmpeg: Asset {
                url: format!("{FFMPEG_BASE}/{ffmpeg}"),
                sums_url: format!("{FFMPEG_BASE}/checksums.sha256"),
                file_name: ffmpeg.into(),
                kind: ffmpeg_kind,
            },
            deno: Asset {
                url: format!("{DENO_BASE}/{deno}"),
                sums_url: format!("{DENO_BASE}/{deno}.sha256sum"),
                file_name: deno.into(),
                kind: AssetKind::Zip,
            },
        })
    }

    /// 実行中のプラットフォーム向けの取得元
    pub fn current() -> Option<Self> {
        Self::for_platform(std::env::consts::OS, std::env::consts::ARCH)
    }

    pub fn get(&self, package: Package) -> &Asset {
        match package {
            Package::YtDlp => &self.ytdlp,
            Package::Ffmpeg => &self.ffmpeg,
            Package::Deno => &self.deno,
        }
    }
}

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

    #[test]
    fn windows_x64向けの取得元() {
        let assets = ReleaseAssets::for_platform("windows", "x86_64").unwrap();

        assert_eq!(
            assets.get(Package::YtDlp),
            &Asset {
                url: "https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/latest/download/yt-dlp.exe".into(),
                sums_url: "https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/latest/download/SHA2-256SUMS".into(),
                file_name: "yt-dlp.exe".into(),
                kind: AssetKind::Executable,
            }
        );
        assert_eq!(
            assets.get(Package::Ffmpeg),
            &Asset {
                url: "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip".into(),
                sums_url: "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/checksums.sha256".into(),
                file_name: "ffmpeg-master-latest-win64-gpl.zip".into(),
                kind: AssetKind::Zip,
            }
        );
        assert_eq!(
            assets.get(Package::Deno),
            &Asset {
                url: "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip".into(),
                sums_url: "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip.sha256sum".into(),
                file_name: "deno-x86_64-pc-windows-msvc.zip".into(),
                kind: AssetKind::Zip,
            }
        );
    }

    #[test]
    fn linux_x64向けの取得元() {
        let assets = ReleaseAssets::for_platform("linux", "x86_64").unwrap();

        let ytdlp = assets.get(Package::YtDlp);
        assert_eq!(ytdlp.file_name, "yt-dlp_linux");
        assert_eq!(ytdlp.kind, AssetKind::Executable);
        let ffmpeg = assets.get(Package::Ffmpeg);
        assert_eq!(ffmpeg.file_name, "ffmpeg-master-latest-linux64-gpl.tar.xz");
        assert_eq!(ffmpeg.kind, AssetKind::TarXz);
        let deno = assets.get(Package::Deno);
        assert_eq!(deno.file_name, "deno-x86_64-unknown-linux-gnu.zip");
        assert_eq!(
            deno.sums_url,
            "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-unknown-linux-gnu.zip.sha256sum"
        );
    }

    #[test]
    fn 未対応のプラットフォームではnoneを返す() {
        // yt-dlp/FFmpeg-Builds が macOS 向けを配布していない
        assert_eq!(ReleaseAssets::for_platform("macos", "aarch64"), None);
        assert_eq!(ReleaseAssets::for_platform("windows", "aarch64"), None);
    }
}
