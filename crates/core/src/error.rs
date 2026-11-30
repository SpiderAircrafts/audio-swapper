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
    #[error(transparent)]
    Probe(#[from] ProbeError),
    #[error(transparent)]
    Loudness(#[from] LoudnessError),
}
