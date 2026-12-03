//! 波形の表示用データ（区間ごとの振幅の最大値）を求める。

use std::ffi::OsString;
use std::ops::Range;
use std::path::Path;

/// 波形の表示用に復号するサンプルレート。形を見るだけなので低くてよい
pub const WAVEFORM_SAMPLE_RATE: u32 = 8_000;
/// 波形の1秒あたりの区間数（10ms ごと）
pub const PEAKS_PER_SEC: u32 = 100;

/// 音声をモノラル・`sample_rate` の 32bit 浮動小数点で標準出力へ復号する ffmpeg の引数。
/// 映像・音声一体型のファイルでも最初の音声だけを使う
pub fn decode_args(audio: &Path, sample_rate: u32) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["-v".into(), "error".into(), "-i".into(), audio.into()];
    args.extend(
        ["-map", "0:a:0", "-ac", "1", "-ar"]
            .into_iter()
            .map(OsString::from),
    );
    args.push(sample_rate.to_string().into());
    args.extend(["-f", "f32le", "-"].into_iter().map(OsString::from));
    args
}

/// [`decode_args`] と同じく復号するが、先頭から `secs` 秒だけを読む。
pub fn decode_head_args(audio: &Path, sample_rate: u32, secs: f64) -> Vec<OsString> {
    let mut args = decode_args(audio, sample_rate);
    // 読む長さは入力側で指定する（入力の前に置く）
    args.splice(2..2, ["-t".into(), secs.to_string().into()]);
    args
}

/// 音声のうち `range`（`sample_rate` での標本番号）の範囲だけを、モノラル・`sample_rate` の
/// 32bit 浮動小数点で標準出力へ復号する ffmpeg の引数。
///
/// 結合時と同じく、先にサンプルレートを変換してから切り出して標本番号をそろえる
pub fn decode_range_args(audio: &Path, sample_rate: u32, range: Range<i64>) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["-v".into(), "error".into(), "-i".into(), audio.into()];
    args.extend(
        ["-map", "0:a:0", "-ac", "1", "-af"]
            .into_iter()
            .map(OsString::from),
    );
    args.push(
        format!(
            "aresample={sample_rate},atrim=start_sample={}:end_sample={}",
            range.start, range.end
        )
        .into(),
    );
    args.extend(["-f", "f32le", "-"].into_iter().map(OsString::from));
    args
}

/// 試聴用に、音声をステレオ・`sample_rate` の 16bit で標準出力へ復号する ffmpeg の引数。
/// 出力装置のサンプルレートで復号し、再生時の変換を省く
pub fn decode_stereo_args(audio: &Path, sample_rate: u32) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["-v".into(), "error".into(), "-i".into(), audio.into()];
    args.extend(
        ["-map", "0:a:0", "-ac", "2", "-ar"]
            .into_iter()
            .map(OsString::from),
    );
    args.push(sample_rate.to_string().into());
    args.extend(["-f", "s16le", "-"].into_iter().map(OsString::from));
    args
}

/// [`decode_stereo_args`] で復号した出力（16bit・リトルエンディアン）を標本の列として読む
pub fn samples_from_s16le(bytes: &[u8]) -> Vec<i16> {
    let (frames, _) = bytes.as_chunks::<2>();
    frames.iter().map(|&b| i16::from_le_bytes(b)).collect()
}

/// [`decode_args`] で復号した出力（32bit 浮動小数点・リトルエンディアン）を標本の列として読む
pub fn samples_from_f32le(bytes: &[u8]) -> Vec<f32> {
    let (frames, _) = bytes.as_chunks::<4>();
    frames.iter().map(|&b| f32::from_le_bytes(b)).collect()
}

/// `samples_per_peak` 標本ごとの区間に分け、区間ごとに振幅の絶対値の最大を求める。
/// 末尾の端数の区間も1区間として含める
pub fn peaks(samples: &[f32], samples_per_peak: usize) -> Vec<f32> {
    samples
        .chunks(samples_per_peak)
        .map(|chunk| chunk.iter().fold(0.0_f32, |max, s| max.max(s.abs())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 区間ごとに振幅の絶対値の最大を求める() {
        let samples = [0.1, -0.5, 0.2, 0.3, -0.1, 0.0];

        assert_eq!(peaks(&samples, 3), vec![0.5, 0.3]);
    }

    #[test]
    fn 端数の区間も1区間として含める() {
        // 音声の末尾を表示から落とさないため
        let samples = [0.1, 0.2, 0.3, -0.9];

        assert_eq!(peaks(&samples, 3), vec![0.3, 0.9]);
    }

    #[test]
    fn 音声が無ければ空() {
        assert_eq!(peaks(&[], 3), Vec::<f32>::new());
    }

    #[test]
    fn 音声をモノラル_指定のサンプルレートの浮動小数点で標準出力へ復号する() {
        let args: Vec<String> = decode_args(Path::new("a.webm"), 8_000)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        #[rustfmt::skip]
        let expected = [
            "-v", "error",
            "-i", "a.webm",
            "-map", "0:a:0", "-ac", "1", "-ar", "8000",
            "-f", "f32le", "-",
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn 復号した出力を標本の列として読む() {
        let bytes: Vec<u8> = [0.5_f32, -0.25]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();

        assert_eq!(samples_from_f32le(&bytes), vec![0.5, -0.25]);
    }

    #[test]
    fn 指定の範囲だけを指定のサンプルレートの標本番号で切り出して復号する() {
        // 結合時と同じく先にサンプルレートを変換してから切り出し、標本番号をそろえる
        let args: Vec<String> = decode_range_args(Path::new("a.wav"), 48_000, 96_000..288_000)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        #[rustfmt::skip]
        let expected = [
            "-v", "error",
            "-i", "a.wav",
            "-map", "0:a:0", "-ac", "1",
            "-af", "aresample=48000,atrim=start_sample=96000:end_sample=288000",
            "-f", "f32le", "-",
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn 先頭から指定の秒数だけを復号する() {
        // 読む長さは入力側で指定し、それより後ろは読み込まない（速さのため）
        let args: Vec<String> = decode_head_args(Path::new("a.webm"), 12_000, 30.0)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        #[rustfmt::skip]
        let expected = [
            "-v", "error",
            "-t", "30",
            "-i", "a.webm",
            "-map", "0:a:0", "-ac", "1", "-ar", "12000",
            "-f", "f32le", "-",
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn 試聴用に音声をステレオ_指定のサンプルレートの16bitで復号する() {
        // 出力装置のサンプルレートで復号し、再生時の変換を省く。試聴用なので 16bit で足り、
        // 長い音声でもメモリを抑えられる
        let args: Vec<String> = decode_stereo_args(Path::new("a.wav"), 44_100)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        #[rustfmt::skip]
        let expected = [
            "-v", "error",
            "-i", "a.wav",
            "-map", "0:a:0", "-ac", "2", "-ar", "44100",
            "-f", "s16le", "-",
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn 復号した16bitの出力を標本の列として読む() {
        let bytes: Vec<u8> = [1000_i16, -2]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();

        assert_eq!(samples_from_s16le(&bytes), vec![1000, -2]);
    }
}
