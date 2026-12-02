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

/// 処理は継続するが利用者に知らせるべき事項。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobWarning {
    /// 映像のみのストリームが無く、映像・音声一体型（低画質のことが多い）を使った
    MuxedFallback,
    /// 差し替え用音声が非可逆圧縮
    LossyAudio { codec: String },
    /// 差し替え用音声が 48kHz 以外
    SampleRate { actual: u32 },
    /// 差し替え用音声が可逆形式で 24bit 未満
    BitDepth { actual: u8 },
    /// 差し替え用音声が浮動小数点 PCM。`normalized` はノーマライズで音割れを防いだか
    FloatSamples { normalized: bool },
}

impl std::fmt::Display for JobWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JobWarning::MuxedFallback => f.write_str(
                "映像のみのストリームが無いため、映像・音声一体型のストリーム（低画質の可能性）を使います",
            ),
            JobWarning::LossyAudio { codec } => write!(
                f,
                "音声が非可逆圧縮（{codec}）です。失われた音質は変換しても戻りません"
            ),
            JobWarning::SampleRate { actual } => write!(
                f,
                "音声のサンプルレートが {actual}Hz です。48kHz へ変換します"
            ),
            JobWarning::BitDepth { actual } => write!(
                f,
                "音声が {actual}bit です。24bit へ変換しますが、失われた階調は戻りません"
            ),
            JobWarning::FloatSamples { normalized: true } => f.write_str(
                "音声が浮動小数点 PCM です。0dBFS を超える部分はノーマライズで音割れを防ぎます",
            ),
            JobWarning::FloatSamples { normalized: false } => f.write_str(
                "音声が浮動小数点 PCM です。0dBFS を超える部分は 24bit 変換で音割れする恐れがあります",
            ),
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

    #[test]
    fn 警告を利用者向けの日本語メッセージにする() {
        assert_eq!(
            JobWarning::MuxedFallback.to_string(),
            "映像のみのストリームが無いため、映像・音声一体型のストリーム（低画質の可能性）を使います"
        );
        assert_eq!(
            JobWarning::LossyAudio {
                codec: "mp3".into()
            }
            .to_string(),
            "音声が非可逆圧縮（mp3）です。失われた音質は変換しても戻りません"
        );
        assert_eq!(
            JobWarning::SampleRate { actual: 44100 }.to_string(),
            "音声のサンプルレートが 44100Hz です。48kHz へ変換します"
        );
        assert_eq!(
            JobWarning::BitDepth { actual: 16 }.to_string(),
            "音声が 16bit です。24bit へ変換しますが、失われた階調は戻りません"
        );
    }

    #[test]
    fn 浮動小数点pcmの警告はノーマライズの有無で音割れへの言及を変える() {
        assert_eq!(
            JobWarning::FloatSamples { normalized: true }.to_string(),
            "音声が浮動小数点 PCM です。0dBFS を超える部分はノーマライズで音割れを防ぎます"
        );
        assert_eq!(
            JobWarning::FloatSamples { normalized: false }.to_string(),
            "音声が浮動小数点 PCM です。0dBFS を超える部分は 24bit 変換で音割れする恐れがあります"
        );
    }
}
