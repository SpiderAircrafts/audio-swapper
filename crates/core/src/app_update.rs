//! アプリの新しい版の確認。
//!
//! 配布ページ（GitHub Pages）に置いた latest.json を読み、今の版より新しければ配布ページの
//! URL を返す。ダウンロードと入れ替えはアプリでは行わず、利用者に配布ページから入れてもらう
//! （アプリの中で実行ファイルを置き換える処理を持たないため）。

use serde::Deserialize;

use crate::install::update::{InstallError, Remote};

/// 最新の版の情報（GitHub Pages。リリースを公開したときにワークフローが書き換える）
pub const LATEST_URL: &str = "https://spideraircrafts.github.io/audio-swapper/latest.json";

/// latest.json の中身
#[derive(Debug, Deserialize)]
struct Latest {
    /// 最新の版（例: 0.6.0）
    version: String,
    /// 配布ページ
    url: String,
}

/// 新しい版があれば配布ページの URL を返す。無ければ `None`
pub async fn check(remote: &impl Remote, current: &str) -> Result<Option<String>, InstallError> {
    let text = remote.text(LATEST_URL).await?;
    let latest: Latest = serde_json::from_str(&text)
        .map_err(|e| InstallError::Http(format!("最新の版の情報を読めません: {e}")))?;
    // 開くのは https のページだけにする（情報が書き換えられても、他の種類の URL を開かないため）
    let page_ok = latest.url.starts_with("https://");
    Ok((page_ok && is_newer(current, &latest.version)).then_some(latest.url))
}

/// `latest` が `current` より新しい版か。「数字.数字.数字」以外の版は新しいと判断しない
pub fn is_newer(current: &str, latest: &str) -> bool {
    match (parse(current), parse(latest)) {
        (Some(current), Some(latest)) => latest > current,
        _ => false,
    }
}

fn parse(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.strip_prefix('v').unwrap_or(version).split('.');
    let mut numbers = [0u64; 3];
    for number in &mut numbers {
        *number = parts.next()?.parse().ok()?;
    }
    parts.next().is_none().then_some(numbers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn 数字の大きい版を新しいと判断する() {
        assert!(is_newer("0.5.0", "0.5.1"));
        assert!(is_newer("0.5.0", "0.6.0"));
        assert!(is_newer("0.5.9", "0.10.0"));
        assert!(is_newer("0.9.9", "1.0.0"));
    }

    #[test]
    fn 同じ版や古い版は新しいと判断しない() {
        assert!(!is_newer("0.5.0", "0.5.0"));
        assert!(!is_newer("0.5.1", "0.5.0"));
        assert!(!is_newer("1.0.0", "0.10.0"));
    }

    #[test]
    fn 先頭のvは無視する() {
        assert!(is_newer("0.5.0", "v0.6.0"));
    }

    #[test]
    fn 読めない版は新しいと判断しない() {
        // 壊れた情報で利用者を誤って案内しないため
        assert!(!is_newer("0.5.0", "最新"));
        assert!(!is_newer("0.5.0", "0.6"));
        assert!(!is_newer("0.5.0", "0.6.0-beta.1"));
    }

    struct FakeRemote(&'static str);

    impl Remote for FakeRemote {
        async fn text(&self, url: &str) -> Result<String, InstallError> {
            assert_eq!(url, LATEST_URL);
            Ok(self.0.to_string())
        }
        async fn download(
            &self,
            _url: &str,
            _dest: &Path,
            _on_progress: impl FnMut(u64, Option<u64>),
        ) -> Result<(), InstallError> {
            unreachable!("確認ではダウンロードしない")
        }
    }

    fn check_with(json: &'static str, current: &str) -> Option<String> {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(check(&FakeRemote(json), current))
            .unwrap()
    }

    const PAGE: &str = "https://spideraircrafts.github.io/audio-swapper/";

    #[test]
    fn 新しい版があれば配布ページのurlを返す() {
        let json =
            r#"{"version":"0.6.0","url":"https://spideraircrafts.github.io/audio-swapper/"}"#;

        assert_eq!(check_with(json, "0.5.0").as_deref(), Some(PAGE));
    }

    #[test]
    fn 新しい版が無ければ何も返さない() {
        let json =
            r#"{"version":"0.5.0","url":"https://spideraircrafts.github.io/audio-swapper/"}"#;

        assert_eq!(check_with(json, "0.5.0"), None);
    }

    #[test]
    fn httpsでない配布ページには案内しない() {
        let json = r#"{"version":"0.6.0","url":"http://example.com/"}"#;

        assert_eq!(check_with(json, "0.5.0"), None);
    }

    #[test]
    fn 読めない情報は失敗にする() {
        let result = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(check(&FakeRemote("<html>"), "0.5.0"));

        assert!(result.is_err());
    }
}
