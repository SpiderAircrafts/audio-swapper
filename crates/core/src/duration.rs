//! 映像と音声の尺（長さ）の比較と、結合時の補正方針の決定。

/// 尺の比較結果と補正方針。
#[derive(Debug, Clone, PartialEq)]
pub struct DurationPlan {
    pub adjustment: Adjustment,
}

/// 結合時の尺の補正方法。
#[derive(Debug, Clone, PartialEq)]
pub enum Adjustment {
    /// 音声末尾を無音で補い、映像の長さに揃える（ffmpeg の `-af apad -shortest`）
    PadAudioToVideo,
    /// 余韻を切らないよう音声を全長使う（`-shortest` を付けない）。
    /// 映像は無劣化コピーでは延長できないため、映像が先に終わる。不足秒数は利用者への警告に使う
    KeepFullAudio { video_shortfall_secs: f64 },
}

/// 映像と音声の長さ（秒）から補正方針を決める。
pub fn plan_duration(video_secs: f64, audio_secs: f64) -> DurationPlan {
    let adjustment = if video_secs > audio_secs {
        Adjustment::PadAudioToVideo
    } else {
        Adjustment::KeepFullAudio {
            video_shortfall_secs: audio_secs - video_secs,
        }
    };
    DurationPlan { adjustment }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 映像の方が長ければ音声末尾を無音で補う() {
        let plan = plan_duration(10.0, 8.0);

        assert_eq!(plan.adjustment, Adjustment::PadAudioToVideo);
    }

    #[test]
    fn 音声の方が長ければ切り詰めず映像の不足秒数を返す() {
        let plan = plan_duration(8.0, 10.5);

        assert_eq!(
            plan.adjustment,
            Adjustment::KeepFullAudio {
                video_shortfall_secs: 2.5
            }
        );
    }
}
