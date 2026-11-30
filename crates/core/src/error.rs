//! 外部バイナリの実行を伴う処理のエラー。

use std::process::ExitStatus;

use crate::binary::Tool;
use crate::loudness::LoudnessError;
use crate::probe::ProbeError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{tool} を起動できません: {source}")]
    Spawn {
        tool: Tool,
        #[source]
        source: std::io::Error,
    },
    #[error("{tool} が異常終了しました（{status}）: {stderr}")]
    Failed {
        tool: Tool,
        status: ExitStatus,
        stderr: String,
    },
    #[error("yt-dlp の動画情報を解析できません: {0}")]
    VideoInfo(#[source] serde_json::Error),
    #[error("yt-dlp のダウンロード結果のファイルが見つかりません")]
    DownloadedFileMissing,
    #[error("動画に利用できる映像ストリームがありません")]
    NoVideoFormat,
    #[error("作業用の一時ディレクトリを作成できません: {0}")]
    WorkDir(#[source] std::io::Error),
    #[error(transparent)]
    Probe(#[from] ProbeError),
    #[error(transparent)]
    Loudness(#[from] LoudnessError),
}
