//! 試聴（位置合わせ画面）の音の重ね方。元動画の音声と音源を、ずらす量・混ぜ具合・左右の振り分けに
//! 従って1フレームずつ重ねる（出力装置への送り出しは別に行う）。

/// 再生中にも変えられる重ね方（出力装置のサンプルレート基準）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mix {
    /// 音源を遅らせるフレーム数（負なら早める）
    pub offset_frames: i64,
    /// 混ぜ具合。0.0=元動画の音声だけ / 0.5=両方 / 1.0=音源だけ
    pub balance: f32,
    /// 元動画の音声を左へ、音源を右へ寄せるか
    pub split: bool,
    /// 音源に掛ける音量（ノーマライズの下げ幅）
    pub audio_gain: f32,
}

/// 左右に分けるとき、反対側を下げる割合
const SPLIT_PAN: f32 = 0.3;

/// 元動画の音声と音源の1フレーム（左, 右）を重ねる。
///
/// 混ぜ具合は中央で両方を等倍にし、端に寄せるほど反対側を下げる（中央で音量が下がらない
/// ようにするため）。重ねて大きくなりすぎた分は、音割れしない範囲に収める
pub fn mix_frame(reference: [f32; 2], audio: [f32; 2], mix: &Mix) -> [f32; 2] {
    let balance = mix.balance.clamp(0.0, 1.0);
    let reference_gain = (2.0 * (1.0 - balance)).min(1.0);
    let audio_gain = (2.0 * balance).min(1.0) * mix.audio_gain;
    let (reference_pan, audio_pan) = if mix.split {
        ([1.0, 1.0 - SPLIT_PAN], [1.0 - SPLIT_PAN, 1.0])
    } else {
        ([1.0, 1.0], [1.0, 1.0])
    };
    [0, 1].map(|ch| {
        (reference[ch] * reference_gain * reference_pan[ch]
            + audio[ch] * audio_gain * audio_pan[ch])
            .clamp(-1.0, 1.0)
    })
}

/// 出力の `frame` フレーム目に使う、元動画の音声と音源のフレーム（左右交互の 16bit 標本から）。
/// 音源は `offset_frames` だけ遅らせた位置を使う。範囲外は無音
pub fn source_frames(
    reference: &[i16],
    audio: &[i16],
    frame: i64,
    offset_frames: i64,
) -> ([f32; 2], [f32; 2]) {
    (at(reference, frame), at(audio, frame - offset_frames))
}

fn at(samples: &[i16], frame: i64) -> [f32; 2] {
    let Ok(i) = usize::try_from(frame) else {
        return [0.0, 0.0];
    };
    match samples.get(i * 2..i * 2 + 2) {
        Some(&[l, r]) => [f32::from(l) / 32768.0, f32::from(r) / 32768.0],
        _ => [0.0, 0.0],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mix(balance: f32, split: bool, audio_gain: f32) -> Mix {
        Mix {
            offset_frames: 0,
            balance,
            split,
            audio_gain,
        }
    }

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
    }

    #[test]
    fn 混ぜ具合が中央なら元動画の音声と音源をどちらもそのままの音量で重ねる() {
        let out = mix_frame([0.2, 0.1], [0.3, 0.4], &mix(0.5, false, 1.0));

        assert!(close(out, [0.5, 0.5]), "{out:?}");
    }

    #[test]
    fn 混ぜ具合が端なら片方だけを鳴らす() {
        assert!(close(
            mix_frame([0.2, 0.1], [0.3, 0.4], &mix(0.0, false, 1.0)),
            [0.2, 0.1]
        ));
        assert!(close(
            mix_frame([0.2, 0.1], [0.3, 0.4], &mix(1.0, false, 1.0)),
            [0.3, 0.4]
        ));
    }

    #[test]
    fn 左右に分けると元動画の音声は左へ_音源は右へ3割寄せる() {
        // 聞き分けやすくするため。反対側を 3 割下げる
        let reference = mix_frame([1.0, 1.0], [0.0, 0.0], &mix(0.5, true, 1.0));
        let audio = mix_frame([0.0, 0.0], [1.0, 1.0], &mix(0.5, true, 1.0));

        assert!(close(reference, [1.0, 0.7]), "{reference:?}");
        assert!(close(audio, [0.7, 1.0]), "{audio:?}");
    }

    #[test]
    fn 音源にはノーマライズの下げ幅を掛ける() {
        let out = mix_frame([0.0, 0.0], [0.8, 0.4], &mix(1.0, false, 0.5));

        assert!(close(out, [0.4, 0.2]), "{out:?}");
    }

    #[test]
    fn 重ねて大きくなりすぎた分は音割れしない範囲に収める() {
        let out = mix_frame([0.8, -0.8], [0.8, -0.8], &mix(0.5, false, 1.0));

        assert!(close(out, [1.0, -1.0]), "{out:?}");
    }

    #[test]
    fn 音源はずらす量だけ前後したフレームを使い_範囲外は無音にする() {
        // 左右交互の 16bit 標本。元動画の音声は 3 フレーム、音源は 2 フレーム
        let reference = [100, 200, 300, 400, 500, 600];
        let audio = [1000, 2000, 3000, 4000];

        // 音源を 1 フレーム遅らせると、出力の 1 フレーム目に音源の 0 フレーム目が来る
        let (r, a) = source_frames(&reference, &audio, 1, 1);
        assert!(close(r, [300.0 / 32768.0, 400.0 / 32768.0]), "{r:?}");
        assert!(close(a, [1000.0 / 32768.0, 2000.0 / 32768.0]), "{a:?}");

        // 遅らせた分の冒頭は、音源が無いので無音
        let (_, a) = source_frames(&reference, &audio, 0, 1);
        assert_eq!(a, [0.0, 0.0]);

        // 元動画の音声の後ろは無音
        let (r, _) = source_frames(&reference, &audio, 5, 0);
        assert_eq!(r, [0.0, 0.0]);
    }
}
