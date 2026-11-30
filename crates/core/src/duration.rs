//! 映像と音声の尺（長さ）の比較と、結合時の補正内容の算出。

/// 尺の比較結果。
#[derive(Debug, Clone, PartialEq)]
pub struct DurationPlan {
    pub adjustment: Adjustment,
    /// 尺の差が大きく、頭出しミスや別バージョン音源の可能性があるため実行前に確認すべきか
    pub needs_confirmation: bool,
}

/// これ以上の尺の差があれば実行確認を求める（秒）
pub const CONFIRMATION_THRESHOLD_SECS: f64 = 5.0;

/// 結合時の尺の補正内容。結合結果は常に映像の長さで終わる。
/// 主目的は音源の差し替えであり、映像の尺を基準とするため。
#[derive(Debug, Clone, PartialEq)]
pub enum Adjustment {
    /// 音声が短い: 末尾に無音を補う秒数
    PadAudio { secs: f64 },
    /// 音声が長い: 末尾を切り捨てる秒数
    TrimAudio { secs: f64 },
    /// 同じ長さ
    None,
}

/// 映像と音声の長さ（秒）から補正内容を求める。
pub fn plan_duration(video_secs: f64, audio_secs: f64) -> DurationPlan {
    let adjustment = if video_secs > audio_secs {
        Adjustment::PadAudio {
            secs: video_secs - audio_secs,
        }
    } else if audio_secs > video_secs {
        Adjustment::TrimAudio {
            secs: audio_secs - video_secs,
        }
    } else {
        Adjustment::None
    };
    DurationPlan {
        adjustment,
        needs_confirmation: (video_secs - audio_secs).abs() >= CONFIRMATION_THRESHOLD_SECS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 映像の方が長ければ音声末尾を無音で補う秒数を返す() {
        let plan = plan_duration(10.0, 8.0);

        assert_eq!(plan.adjustment, Adjustment::PadAudio { secs: 2.0 });
    }

    #[test]
    fn 音声の方が長ければ映像の長さで切り捨てる秒数を返す() {
        let plan = plan_duration(8.0, 10.5);

        assert_eq!(plan.adjustment, Adjustment::TrimAudio { secs: 2.5 });
    }

    #[test]
    fn 同じ長さなら補正しない() {
        let plan = plan_duration(10.0, 10.0);

        assert_eq!(plan.adjustment, Adjustment::None);
    }

    #[test]
    fn 差が5秒以上なら実行確認を求める() {
        // 頭出しミスや別バージョンの音源を指定した可能性があるため
        let plan = plan_duration(100.0, 95.0);

        assert!(plan.needs_confirmation);
    }

    #[test]
    fn 差が5秒未満なら実行確認は不要() {
        let plan = plan_duration(100.0, 95.01);

        assert!(!plan.needs_confirmation);
    }

    #[test]
    fn 音声の方が5秒以上長い場合も実行確認を求める() {
        let plan = plan_duration(95.0, 100.0);

        assert!(plan.needs_confirmation);
    }
}
