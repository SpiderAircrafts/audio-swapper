//! 結合テスト用の合成曲（コード・ベース・メロディ・ドラム）。
//!
//! キー違いの音源の位置合わせを試すため、繰り返しの少ない曲を作る。
//! 単体テスト（`align::features`）にも同じ作りの曲があるが、結合テストからは使えないため別に持つ

use std::f32::consts::PI;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use audio_swapper_core::binary::{Tool, Toolset};

/// 曲を作るサンプルレート（書き出す際に 48kHz へ変換する）
const RATE: usize = 12_000;

struct Lcg(u32);

impl Lcg {
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
    fn signed(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.unit() * n as f32) as usize % n
    }
}

/// 120 BPM・4/4 で 30 小節（60 秒）の曲。`seed` で曲（コード進行・メロディ・ドラムの細部）が決まる
pub fn render(seed: u32) -> Vec<f32> {
    let mut rng = Lcg(seed);
    let mut out = vec![0.0f32; RATE * 60];
    let chords: [[i32; 3]; 6] = [
        [0, 4, 7],
        [2, 5, 9],
        [4, 7, 11],
        [5, 9, 12],
        [7, 11, 14],
        [9, 12, 16],
    ];
    let hz = |m: i32| 440.0 * 2f32.powf((m - 69) as f32 / 12.0);
    for bar in 0..30 {
        let t0 = bar as f32 * 2.0;
        let chord = chords[rng.below(6)];
        for &n in &chord {
            note(&mut out, t0, 2.0, hz(60 + n), 0.05, 0.0);
        }
        for beat in 0..4 {
            note(
                &mut out,
                t0 + beat as f32 * 0.5,
                0.45,
                hz(36 + chord[0]),
                0.18,
                0.25,
            );
        }
        for at in [0.0, 1.0] {
            hit(&mut out, t0 + at, 0.6, 0.12, &mut rng);
        }
        if rng.unit() < 0.35 {
            hit(&mut out, t0 + 1.25, 0.5, 0.12, &mut rng);
        }
        for at in [0.5, 1.5] {
            hit(&mut out, t0 + at, 0.3, 0.08, &mut rng);
        }
        for eighth in 0..8 {
            let amp = 0.05 + 0.04 * rng.unit();
            hit(&mut out, t0 + eighth as f32 * 0.25, amp, 0.015, &mut rng);
            if rng.unit() < 0.65 {
                let m = 72 + chord[rng.below(3)];
                note(&mut out, t0 + eighth as f32 * 0.25, 0.24, hz(m), 0.09, 0.4);
            }
        }
    }
    out
}

fn note(out: &mut [f32], at: f32, secs: f32, hz: f32, amp: f32, decay: f32) {
    let start = (at * RATE as f32) as usize;
    for i in 0..(secs * RATE as f32) as usize {
        let Some(o) = out.get_mut(start + i) else {
            break;
        };
        let t = i as f32 / RATE as f32;
        let envelope = (t / 0.01).min(1.0) * if decay > 0.0 { (-t / decay).exp() } else { 1.0 };
        let wave = (2.0 * PI * hz * t).sin() + 0.3 * (4.0 * PI * hz * t).sin();
        *o += amp * envelope * wave;
    }
}

fn hit(out: &mut [f32], at: f32, amp: f32, decay: f32, rng: &mut Lcg) {
    let start = (at * RATE as f32) as usize;
    for i in 0..(decay * 4.0 * RATE as f32) as usize {
        let Some(o) = out.get_mut(start + i) else {
            break;
        };
        *o += amp * rng.signed() * (-(i as f32) / (RATE as f32 * decay)).exp();
    }
}

/// 曲を 48kHz に変換して書き出す。`filter` でキーを変えたり冒頭を切ったりする
pub fn write(
    tools: &Toolset,
    samples: &[f32],
    filter: &str,
    codec: &[&str],
    out: &Path,
) -> PathBuf {
    let mut child = Command::new(tools.path(Tool::Ffmpeg))
        .args([
            "-v", "error", "-y", "-f", "f32le", "-ar", "12000", "-ac", "1", "-i", "-",
        ])
        .args(["-af", &format!("aresample=48000,{filter}")])
        .args(codec)
        .arg(out)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    child.stdin.take().unwrap().write_all(&bytes).unwrap();
    assert!(child.wait().unwrap().success(), "書き出しに失敗: {out:?}");
    out.to_path_buf()
}
