//! HTTP による配布物の取得（[`Remote`] の本番実装）。
//!
//! 実際のネットワークに依存するためテストは置かず、CLI での手動確認とする。

use std::path::Path;

use tokio::io::AsyncWriteExt;

use super::update::{InstallError, Remote};

/// GitHub Releases から配布物を取得する。
#[derive(Debug, Clone)]
pub struct HttpRemote {
    client: reqwest::Client,
}

impl HttpRemote {
    pub fn new() -> Result<Self, InstallError> {
        let client = reqwest::Client::builder()
            // 利用者を特定できる情報は送らず、アプリ名と版のみを名乗る
            .user_agent(concat!("audio-swapper/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(http_error)?;
        Ok(Self { client })
    }

    async fn get(&self, url: &str) -> Result<reqwest::Response, InstallError> {
        self.client
            .get(url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(http_error)
    }
}

impl Remote for HttpRemote {
    async fn text(&self, url: &str) -> Result<String, InstallError> {
        self.get(url).await?.text().await.map_err(http_error)
    }

    async fn download(
        &self,
        url: &str,
        dest: &Path,
        mut on_progress: impl FnMut(u64, Option<u64>),
    ) -> Result<(), InstallError> {
        let mut response = self.get(url).await?;
        let total = response.content_length();
        let mut file = tokio::fs::File::create(dest).await?;
        let mut downloaded = 0u64;
        // ffmpeg は約 200MB あるため、メモリに載せず受信しながら書き出す
        while let Some(chunk) = response.chunk().await.map_err(http_error)? {
            file.write_all(&chunk).await?;
            downloaded += chunk.len() as u64;
            on_progress(downloaded, total);
        }
        file.flush().await?;
        Ok(())
    }
}

fn http_error(e: reqwest::Error) -> InstallError {
    InstallError::Http(e.to_string())
}
