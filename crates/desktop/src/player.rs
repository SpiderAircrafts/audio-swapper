//! 試聴の音を rodio で鳴らす。元動画の音声と音源は 48kHz・ステレオで持ち、出力装置の形式・
//! サンプルレートへの変換は rodio に任せる（ずらす量を、装置にかかわらず 48kHz の標本単位で保つため）。

use std::num::NonZero;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::time::Duration;

use rodio::Source;

use crate::preview::{Mix, mix_frame, source_frames};

/// 試聴の音のサンプルレート（出力と同じ 48kHz）
pub const PREVIEW_RATE: u32 = 48_000;

/// 試聴に使う、元動画の音声と音源（48kHz・ステレオ・左右交互の 16bit 標本）。
#[derive(Debug, Default)]
pub struct Tracks {
    /// 元動画の音声。無音の動画では空
    pub reference: Vec<i16>,
    pub audio: Vec<i16>,
}

/// 再生中に外から読み書きする値。音の処理を止めないよう、ロックではなく原子的な値で持つ
#[derive(Debug)]
pub struct Controls {
    offset_frames: AtomicI64,
    balance: AtomicU32,
    split: AtomicBool,
    audio_gain: AtomicU32,
    /// 取り出し終えたフレーム（動画の時間・48kHz）
    pulled: AtomicI64,
    finished: AtomicBool,
}

impl Controls {
    pub fn new(mix: &Mix) -> Self {
        let controls = Self {
            offset_frames: AtomicI64::new(0),
            balance: AtomicU32::new(0),
            split: AtomicBool::new(false),
            audio_gain: AtomicU32::new(0),
            pulled: AtomicI64::new(0),
            finished: AtomicBool::new(false),
        };
        controls.set(mix);
        controls
    }

    /// 重ね方を変える。次に出すフレームから反映する
    pub fn set(&self, mix: &Mix) {
        self.offset_frames
            .store(mix.offset_frames, Ordering::Relaxed);
        self.balance.store(mix.balance.to_bits(), Ordering::Relaxed);
        self.split.store(mix.split, Ordering::Relaxed);
        self.audio_gain
            .store(mix.audio_gain.to_bits(), Ordering::Relaxed);
    }

    fn get(&self) -> Mix {
        Mix {
            offset_frames: self.offset_frames.load(Ordering::Relaxed),
            balance: f32::from_bits(self.balance.load(Ordering::Relaxed)),
            split: self.split.load(Ordering::Relaxed),
            audio_gain: f32::from_bits(self.audio_gain.load(Ordering::Relaxed)),
        }
    }

    pub fn pulled_frames(&self) -> i64 {
        self.pulled.load(Ordering::Relaxed)
    }

    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Relaxed)
    }
}

/// 元動画の音声と音源を重ねた音を、48kHz・ステレオで出す rodio の Source。
pub struct PreviewSource {
    tracks: Arc<Tracks>,
    controls: Arc<Controls>,
    frame: i64,
    end: i64,
    channel: usize,
    current: [f32; 2],
}

impl PreviewSource {
    /// `from_frame`（動画の時間・48kHz）から出す。元動画の音声の最後で終わる
    /// （元動画に音声が無ければ、ずらした音源の最後で終わる）
    pub fn new(tracks: Arc<Tracks>, controls: Arc<Controls>, from_frame: i64) -> Self {
        let end = if tracks.reference.is_empty() {
            (tracks.audio.len() / 2) as i64 + controls.get().offset_frames
        } else {
            (tracks.reference.len() / 2) as i64
        };
        controls.pulled.store(from_frame, Ordering::Relaxed);
        Self {
            tracks,
            controls,
            frame: from_frame,
            end,
            channel: 0,
            current: [0.0; 2],
        }
    }
}

impl Iterator for PreviewSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.frame >= self.end {
            self.controls.finished.store(true, Ordering::Relaxed);
            return None;
        }
        if self.channel == 0 {
            let mix = self.controls.get();
            let (reference, audio) = source_frames(
                &self.tracks.reference,
                &self.tracks.audio,
                self.frame,
                mix.offset_frames,
            );
            self.current = mix_frame(reference, audio, &mix);
        }
        let value = self.current[self.channel];
        self.channel += 1;
        if self.channel == 2 {
            self.channel = 0;
            self.frame += 1;
            self.controls.pulled.store(self.frame, Ordering::Relaxed);
        }
        Some(value)
    }
}

impl Source for PreviewSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        NonZero::new(2).expect("2 は 0 でない")
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        NonZero::new(PREVIEW_RATE).expect("48000 は 0 でない")
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// 再生中の試聴。破棄すると止まる。
pub struct Player {
    _sink: rodio::MixerDeviceSink,
    controls: Arc<Controls>,
    start: i64,
    /// 出力の手前の待ち行列の長さ（48kHz のフレーム）
    lead: i64,
}

impl Player {
    /// 既定の出力装置で、`from_frame`（動画の時間・48kHz）から再生を始める
    pub fn start(tracks: Arc<Tracks>, from_frame: i64, mix: &Mix) -> Result<Self, String> {
        let mut sink = rodio::DeviceSinkBuilder::open_default_sink().map_err(|e| e.to_string())?;
        // 止めるたびに標準エラー出力へ知らせを書かないようにする
        sink.log_on_drop(false);
        let config = sink.config();
        let lead = match config.buffer_size() {
            rodio::cpal::BufferSize::Fixed(frames) => {
                i64::from(*frames) * i64::from(PREVIEW_RATE) / i64::from(config.sample_rate().get())
            }
            rodio::cpal::BufferSize::Default => 0,
        };
        let controls = Arc::new(Controls::new(mix));
        sink.mixer().add(PreviewSource::new(
            tracks,
            Arc::clone(&controls),
            from_frame,
        ));
        Ok(Self {
            _sink: sink,
            controls,
            start: from_frame,
            lead,
        })
    }

    /// 重ね方を変える（次に出すフレームから反映する）
    pub fn set_mix(&self, mix: &Mix) {
        self.controls.set(mix);
    }

    /// 聞こえている位置（48kHz のフレーム）。最後まで再生したら `None`
    pub fn position(&self) -> Option<i64> {
        (!self.controls.is_finished())
            .then(|| heard_position(self.controls.pulled_frames(), self.lead, self.start))
    }
}

/// 聞こえている位置（48kHz のフレーム）。rodio は出力の手前の待ち行列の分だけ実際の音より
/// 先に取り出すため、その分を引く。再生を始めた位置より前には戻さない
pub fn heard_position(pulled: i64, lead: i64, start: i64) -> i64 {
    (pulled - lead).max(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracks() -> Arc<Tracks> {
        // 左右交互の 16bit 標本。元動画の音声は 3 フレーム、音源は 3 フレーム
        Arc::new(Tracks {
            reference: vec![100, 200, 300, 400, 500, 600],
            audio: vec![1000, 2000, 3000, 4000, 5000, 6000],
        })
    }

    fn reference_only() -> Mix {
        Mix {
            offset_frames: 0,
            balance: 0.0,
            split: false,
            audio_gain: 1.0,
        }
    }

    fn sample(v: i16) -> f32 {
        f32::from(v) / 32768.0
    }

    #[test]
    fn 再生を始めた位置から重ねた音を左右交互に出す() {
        let controls = Arc::new(Controls::new(&reference_only()));
        let mut source = PreviewSource::new(tracks(), Arc::clone(&controls), 1);

        assert_eq!(source.next(), Some(sample(300)));
        assert_eq!(source.next(), Some(sample(400)));
        // 1 フレームを出し終えたら、出したフレーム数を数える
        assert_eq!(controls.pulled_frames(), 2);
    }

    #[test]
    fn 元動画の音声の最後まで出したら終わる() {
        let controls = Arc::new(Controls::new(&reference_only()));
        let mut source = PreviewSource::new(tracks(), Arc::clone(&controls), 2);

        assert_eq!(source.next(), Some(sample(500)));
        assert_eq!(source.next(), Some(sample(600)));
        assert_eq!(source.next(), None);
        assert!(controls.is_finished());
    }

    #[test]
    fn 再生中に重ね方を変えると次のフレームから反映する() {
        let controls = Arc::new(Controls::new(&Mix {
            balance: 1.0,
            ..reference_only()
        }));
        let mut source = PreviewSource::new(tracks(), Arc::clone(&controls), 1);
        assert_eq!(source.next(), Some(sample(3000)));
        assert_eq!(source.next(), Some(sample(4000)));

        // 音源を 1 フレーム遅らせる
        controls.set(&Mix {
            offset_frames: 1,
            balance: 1.0,
            ..reference_only()
        });

        assert_eq!(source.next(), Some(sample(3000)));
    }

    #[test]
    fn 聞こえている位置は取り出したフレーム数から出力の先読み分を引いて求める() {
        // rodio は出力の手前に待ち行列を持ち、実際の音より先に取り出す
        assert_eq!(heard_position(96_000, 2_048, 0), 96_000 - 2_048);
        // 再生を始めた位置より前には戻さない
        assert_eq!(heard_position(48_100, 2_048, 48_000), 48_000);
    }
}
