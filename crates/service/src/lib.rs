//! UI と実行環境の境界。
//!
//! UI はこのクレートのトレイトと型だけに依存し、処理の実体（同一プロセスで core を呼ぶ
//! デスクトップ版 / HTTP 越しにサーバーを呼ぶ Web 版）は実装側で差し替える。

/// 利用者が指定する処理オプション。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobOptions {
    /// 短辺 1440 未満の映像を 1440p へアップスケールするか
    pub upscale: bool,
    /// YouTube の再生音量（-14 LUFS）に合わせて音声を下げるか
    pub normalize: bool,
}

impl Default for JobOptions {
    fn default() -> Self {
        Self {
            upscale: false,
            normalize: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 処理オプションの既定はアップスケールせずノーマライズする() {
        let options = JobOptions::default();

        assert!(!options.upscale);
        assert!(options.normalize);
    }
}
