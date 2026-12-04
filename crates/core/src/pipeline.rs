//! 音源差し替えの一連の処理（動画情報取得 → 映像選定 → ダウンロード → 解析 →
//! ラウドネス測定 → 結合）。CLI / GUI から共通に使う。

use std::path::{Path, PathBuf};

use crate::align::features::{self, FEATURE_SAMPLE_RATE};
use crate::align::{COARSE_SAMPLE_RATE, Segment, estimate_lag, pick_segment, refine_lag};
use crate::error::Error;
use crate::loudness::normalization_gain_db;
use crate::muxer::{MuxOptions, MuxPaths, plan_output};
use crate::naming::file_stem_from_title;
use crate::probe::{AudioWarning, RECOMMENDED_SAMPLE_RATE, audio_warnings};
use crate::runner::Runner;
use crate::waveform::{PEAKS_PER_SEC, WAVEFORM_SAMPLE_RATE, peaks};
use crate::ytdlp::{
    DownloadProgress, DownloadSource, StreamSource, VideoInfo, select_audio, select_best_video,
};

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
    std::fs::create_dir_all(runner.temp_dir()).map_err(Error::WorkDir)?;
    let work_dir = tempfile::tempdir_in(runner.temp_dir()).map_err(Error::WorkDir)?;
    let video = download_format(
        runner,
        url,
        info,
        &format.format_id,
        work_dir.path(),
        |progress| {
            let fraction = progress
                .total
                .filter(|&total| total > 0)
                .map(|total| (progress.downloaded as f64 / total as f64).min(1.0));
            on_event(Event::Downloading { fraction });
        },
    )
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
        let loudness = runner
            .measure_loudness(audio, source.duration_secs, options.audio_offset_samples)
            .await?;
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

/// 標本単位で詰める区間の長さ（秒）
const REFINE_WINDOW_SECS: u32 = 4;

/// 特徴（音の出だし・和音の流れ）で比べるとき、まず先頭からこの長さだけを使う。
/// はっきりしなければ全体で比べ直す（冒頭に曲が無い動画や、際立ちの弱い曲のため）
const FEATURE_HEAD_SECS: f64 = 30.0;

/// 推定した、音源をずらす量。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OffsetEstimate {
    /// 出力の 48kHz での標本数。正で音源を遅らせ、負で早める
    pub samples: i64,
    /// 一致する位置が十分に際立っていたか。際立たない場合も候補の位置を返し、
    /// 画面で「自信が低い」と知らせる
    pub confident: bool,
}

/// 元動画の音声 `reference` に音源 `target` を重ねるには、音源を何標本（出力の 48kHz）
/// 遅らせればよいかを推定する。
///
/// 1. 波形で比べる。同じ録音でキーが同じなら、標本単位で求まる
/// 2. 1 で決めきれなければ（キー違い・カバーなど）、音の出だしと和音の流れで比べる。
///    まず先頭の 30 秒で比べ、はっきりしなければ全体で比べ直す。精度は 1〜2ms 程度
///
/// どちらの音声も無音などで手がかりが無ければ `None`
pub async fn estimate_offset(
    runner: &Runner,
    reference: &Path,
    target: &Path,
) -> Result<Option<OffsetEstimate>, Error> {
    if let Some(samples) = estimate_by_waveform(runner, reference, target).await? {
        return Ok(Some(OffsetEstimate {
            samples,
            confident: true,
        }));
    }
    let head = estimate_by_features(runner, reference, target, Some(FEATURE_HEAD_SECS)).await?;
    if head.is_some_and(|e| e.confident) {
        return Ok(head);
    }
    let whole = estimate_by_features(runner, reference, target, None).await?;
    Ok(whole.or(head))
}

/// 音の出だしと和音の流れで比べる。`limit` 秒を指定すると、どちらも先頭からその長さだけを使う
async fn estimate_by_features(
    runner: &Runner,
    reference: &Path,
    target: &Path,
    limit: Option<f64>,
) -> Result<Option<OffsetEstimate>, Error> {
    let decode = async |audio: &Path| match limit {
        Some(secs) => {
            runner
                .decode_mono_head(audio, FEATURE_SAMPLE_RATE, secs)
                .await
        }
        None => runner.decode_mono(audio, FEATURE_SAMPLE_RATE).await,
    };
    let reference = features::extract(&decode(reference).await?);
    let target = features::extract(&decode(target).await?);
    let Some(alignment) = features::estimate(&reference, &target) else {
        return Ok(None);
    };
    let samples_per_frame =
        (features::HOP as u32 * RECOMMENDED_SAMPLE_RATE / FEATURE_SAMPLE_RATE) as f32;
    Ok(Some(OffsetEstimate {
        samples: (alignment.lag_frames * samples_per_frame).round() as i64,
        confident: alignment.prominence >= features::CONFIDENT_PROMINENCE,
    }))
}

/// 波形で比べる（同じ録音でキーが同じ場合）。全体を低いサンプルレートで比べて大まかな
/// 位置を求め、一致する位置が際立たなければ `None` を返す。際立てば、その周辺の短い
/// 区間だけを 48kHz で比べて標本単位まで詰める
async fn estimate_by_waveform(
    runner: &Runner,
    reference: &Path,
    target: &Path,
) -> Result<Option<i64>, Error> {
    let coarse_reference = runner.decode_mono(reference, COARSE_SAMPLE_RATE).await?;
    let coarse_target = runner.decode_mono(target, COARSE_SAMPLE_RATE).await?;
    let Some(coarse) = estimate_lag(&coarse_reference, &coarse_target) else {
        return Ok(None);
    };
    let scale = i64::from(RECOMMENDED_SAMPLE_RATE / COARSE_SAMPLE_RATE);
    let lag = coarse.lag * scale;
    let window = (COARSE_SAMPLE_RATE * REFINE_WINDOW_SECS) as usize;
    let Some(segment) = pick_segment(&coarse_reference, coarse_target.len(), coarse.lag, window)
    else {
        return Ok(Some(lag));
    };

    // 大まかな推定は 48kHz で最大 scale/2 標本ずれるため、余裕を見てその4倍の幅で詰める
    let radius = scale * 2;
    let reference_range = segment.start as i64 * scale..segment.end as i64 * scale;
    let target_range =
        (reference_range.start - lag - radius).max(0)..(reference_range.end - lag + radius).max(0);
    let reference_samples = runner
        .decode_mono_range(reference, RECOMMENDED_SAMPLE_RATE, reference_range.clone())
        .await?;
    let target_samples = runner
        .decode_mono_range(target, RECOMMENDED_SAMPLE_RATE, target_range.clone())
        .await?;
    let refined = refine_lag(
        Segment {
            start: reference_range.start,
            samples: &reference_samples,
        },
        Segment {
            start: target_range.start,
            samples: &target_samples,
        },
        lag - radius..=lag + radius,
    );
    Ok(Some(refined.unwrap_or(lag)))
}

/// 音声ファイルから、波形の表示用データ（10ms ごとの振幅の最大）を作る。
pub async fn load_waveform(runner: &Runner, audio: &Path) -> Result<Vec<f32>, Error> {
    let samples = runner.decode_mono(audio, WAVEFORM_SAMPLE_RATE).await?;
    Ok(peaks(
        &samples,
        (WAVEFORM_SAMPLE_RATE / PEAKS_PER_SEC) as usize,
    ))
}

/// 位置合わせに使う元動画の音声を `dir` へダウンロードし、保存先を返す。
///
/// 位置合わせ画面では映像を先読みせず、音声だけを先に取得する。
/// 元動画に音声が無ければ（無音の動画など）`None`
pub async fn download_reference_audio(
    runner: &Runner,
    url: &str,
    info: &VideoInfo,
    dir: &Path,
) -> Result<Option<PathBuf>, Error> {
    let Some(format) = select_audio(&info.formats) else {
        return Ok(None);
    };
    let path = download_format(runner, url, info, &format.format_id, dir, |_| {}).await?;
    Ok(Some(path))
}

/// 選んだフォーマットを `dir` へダウンロードする。
///
/// 取得済みの動画情報を yt-dlp へ渡し、動画情報の取得し直し（約3秒）と取得直後に求められる
/// 待ち（約5秒）を省く。動画情報の取得から時間がたちすぎてダウンロード先の URL が切れている
/// 場合などに備え、失敗したら URL から取得し直してもう一度ダウンロードする
async fn download_format(
    runner: &Runner,
    url: &str,
    info: &VideoInfo,
    format_id: &str,
    dir: &Path,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<PathBuf, Error> {
    if !info.source_json.is_empty() {
        let info_json = dir.join("info.json");
        if std::fs::write(&info_json, &info.source_json).is_ok() {
            let source = DownloadSource::InfoJson(&info_json);
            if let Ok(path) = runner
                .download_video(source, format_id, dir, &mut on_progress)
                .await
            {
                return Ok(path);
            }
        }
    }
    runner
        .download_video(DownloadSource::Url(url), format_id, dir, on_progress)
        .await
}
