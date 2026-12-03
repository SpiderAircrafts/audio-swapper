//! 音源差し替えの一連の処理（動画情報取得 → 映像選定 → ダウンロード → 解析 →
//! ラウドネス測定 → 結合）。CLI / GUI から共通に使う。

use std::path::{Path, PathBuf};

use crate::error::Error;
use crate::loudness::normalization_gain_db;
use crate::muxer::{MuxOptions, MuxPaths, plan_output};
use crate::naming::file_stem_from_title;
use crate::probe::{AudioWarning, audio_warnings};
use crate::runner::Runner;
use crate::ytdlp::{StreamSource, VideoInfo, select_best_video};

/// 処理の進行状況の通知。
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    FetchingInfo,
    /// 結合に使う映像ストリームを決定した
    VideoSelected {
        format_id: String,
        width: Option<u32>,
        height: Option<u32>,
        vcodec: Option<String>,
        dynamic_range: Option<String>,
    },
    /// 映像のダウンロードの進捗（0.0〜1.0）。総量が分からない間は `None`
    Downloading {
        fraction: Option<f64>,
    },
    Analyzing,
    MeasuringLoudness,
    /// 結合の進捗（0.0〜1.0）
    Muxing {
        fraction: f64,
    },
    Warning(Warning),
}

/// 処理は継続するが利用者に知らせるべき事項。
#[derive(Debug, Clone, PartialEq)]
pub enum Warning {
    /// 映像のみのストリームが無く、映像・音声一体型（低画質のことが多い）を使った
    MuxedFallback,
    Audio(AudioWarning),
}

/// YouTube の動画の音源を差し替えたファイルを作り、そのパスを返す。
///
/// 出力先は動画タイトル（ファイル名に使える形へ変換済み）と拡張子から `output` で決める。
pub async fn swap_audio(
    runner: &Runner,
    url: &str,
    audio: &Path,
    options: &MuxOptions,
    output: impl FnOnce(&str, &str) -> PathBuf,
    on_event: &mut impl FnMut(Event),
) -> Result<PathBuf, Error> {
    on_event(Event::FetchingInfo);
    let info = runner.fetch_info(url).await?;
    swap_audio_with_info(runner, url, &info, audio, options, output, on_event).await
}

/// 取得済みの動画情報を使って [`swap_audio`] と同じ処理を行う。
///
/// GUI では URL の入力直後に動画情報を取得して表示するため、それを使い回して取得し直さない
pub async fn swap_audio_with_info(
    runner: &Runner,
    url: &str,
    info: &VideoInfo,
    audio: &Path,
    options: &MuxOptions,
    output: impl FnOnce(&str, &str) -> PathBuf,
    on_event: &mut impl FnMut(Event),
) -> Result<PathBuf, Error> {
    let selected = select_best_video(&info.formats).ok_or(Error::NoVideoFormat)?;
    let format = selected.format;
    on_event(Event::VideoSelected {
        format_id: format.format_id.clone(),
        width: format.width,
        height: format.height,
        vcodec: format.vcodec.clone(),
        dynamic_range: format.dynamic_range.clone(),
    });
    if selected.source == StreamSource::Muxed {
        on_event(Event::Warning(Warning::MuxedFallback));
    }

    on_event(Event::Downloading { fraction: None });
    // ダウンロードした映像は結合後に不要なため、一時ディレクトリごと破棄する
    let work_dir = tempfile::tempdir().map_err(Error::WorkDir)?;
    let video = runner
        .download_video(url, &format.format_id, work_dir.path(), |progress| {
            let fraction = progress
                .total
                .filter(|&total| total > 0)
                .map(|total| (progress.downloaded as f64 / total as f64).min(1.0));
            on_event(Event::Downloading { fraction });
        })
        .await?;

    let stem = file_stem_from_title(&info.title);
    mux_local(
        runner,
        &video,
        audio,
        options,
        |ext| output(&stem, ext),
        on_event,
    )
    .await
}

/// ダウンロード済みの映像と差し替え用音声を結合し、出力ファイルのパスを返す。
///
/// 出力先は拡張子（結合方式により mkv / mov）から `output` で決める。
pub async fn mux_local(
    runner: &Runner,
    video: &Path,
    audio: &Path,
    options: &MuxOptions,
    output: impl FnOnce(&str) -> PathBuf,
    on_event: &mut impl FnMut(Event),
) -> Result<PathBuf, Error> {
    on_event(Event::Analyzing);
    let source = runner.probe_video(video).await?;
    let source_audio = runner.probe_audio(audio).await?;
    for warning in audio_warnings(&source_audio) {
        on_event(Event::Warning(Warning::Audio(warning)));
    }

    let mut plan = plan_output(&source, options);
    if options.normalize {
        on_event(Event::MeasuringLoudness);
        let loudness = runner.measure_loudness(audio, source.duration_secs).await?;
        plan.audio_gain_db = normalization_gain_db(loudness);
    }

    let paths = MuxPaths {
        video: video.to_path_buf(),
        audio: audio.to_path_buf(),
        output: output(plan.extension()),
    };
    let total = plan.duration_secs;
    runner
        .mux(&paths, &plan, |progress| {
            let fraction = if progress.finished {
                1.0
            } else {
                progress
                    .out_time_secs
                    .map_or(0.0, |t| (t / total).clamp(0.0, 1.0))
            };
            on_event(Event::Muxing { fraction });
        })
        .await?;
    Ok(paths.output)
}
