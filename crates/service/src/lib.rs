//! UI と実行環境の境界。
//!
//! UI はこのクレートのトレイトと型だけに依存し、処理の実体（同一プロセスで core を呼ぶ
//! デスクトップ版 / HTTP 越しにサーバーを呼ぶ Web 版）は実装側で差し替える。

use std::future::Future;
use std::path::PathBuf;

/// UI から処理の実体を呼び出す窓口。
///
/// 返す Future は `Send` を要求しない。UI のイベントループ上（`slint::spawn_local` 等）で
/// 実行するためで、Web 版（WASM）の HTTP 通信の Future も `Send` ではないため
pub trait MuxerService {
    /// 外部ツール（yt-dlp / ffmpeg / deno）を用意・更新する。起動時に呼ぶ。
    fn prepare_tools(
        &self,
        on_event: impl FnMut(ToolsEvent) + 'static,
    ) -> impl Future<Output = Result<ToolsReport, ServiceError>>;

    /// 元動画の情報を取得する。URL の入力直後に、処理を始める前の確認として表示する
    fn inspect_video(
        &self,
        url: String,
    ) -> impl Future<Output = Result<VideoPreview, ServiceError>>;

    /// 差し替える音声の情報を取得する。音源の指定直後に表示する
    fn inspect_audio(
        &self,
        path: PathBuf,
    ) -> impl Future<Output = Result<AudioPreview, ServiceError>>;

    /// 位置合わせ画面で比べる元動画の音声を取得し、その波形を返す。
    /// 元動画に音声が無ければ（無音の動画など）`None`
    fn load_reference(
        &self,
        url: String,
    ) -> impl Future<Output = Result<Option<Waveform>, ServiceError>>;

    /// 音源の、元動画の長さ（`duration_secs`）の範囲をノーマライズするときの下げ幅（dB、0 以下）。
    /// 位置合わせ画面で、ノーマライズした波形の高さを示すために使う
    fn measure_gain(
        &self,
        audio: PathBuf,
        duration_secs: f64,
    ) -> impl Future<Output = Result<f64, ServiceError>>;

    /// 音源をずらす量を推定する（自動で合わせる）。一致する位置が際立たない場合も候補を返し、
    /// 自信の有無を添える。どちらかが無音などで手がかりが無ければ `None`。
    /// [`Self::load_reference`] の後に呼ぶ
    fn estimate_offset(
        &self,
        url: String,
        audio: PathBuf,
    ) -> impl Future<Output = Result<Option<OffsetEstimate>, ServiceError>>;

    /// 試聴の準備。元動画の音声と音源を、出力装置で鳴らせる形で手元に読み込む。
    /// [`Self::load_reference`] の後に呼ぶ（元動画に音声が無ければ音源だけを鳴らす）
    fn prepare_preview(
        &self,
        url: String,
        audio: PathBuf,
    ) -> impl Future<Output = Result<(), ServiceError>>;

    /// 試聴を `from_secs`（動画の時間）から再生する。準備していなければ失敗する
    fn play_preview(&self, from_secs: f64, mix: PreviewMix) -> Result<(), ServiceError>;

    /// 再生中の重ね方を変える（すぐに反映する）
    fn set_preview_mix(&self, mix: PreviewMix);

    /// 試聴を止める
    fn stop_preview(&self);

    /// 再生している位置（動画の時間・秒）。止まっている・最後まで再生したら `None`
    fn preview_position(&self) -> Option<f64>;

    /// アプリの新しい版があれば、その配布ページの URL を返す。確かめられなかった場合も `None`
    /// （起動のたびに確かめ、届かなくてもアプリの動作には影響させない）
    fn check_app_update(&self) -> impl Future<Output = Option<String>>;

    /// 「キャッシュの削除」で消すものとそれぞれの大きさ。作った動画と外部ツールは含めない
    fn cache_usage(&self) -> impl Future<Output = Result<Vec<CacheEntry>, ServiceError>>;

    /// キャッシュを削除し、空けた大きさ（バイト）を返す
    fn clear_cache(&self) -> impl Future<Output = Result<u64, ServiceError>>;

    /// 音源を差し替えた動画を作る。
    ///
    /// 返された Future を破棄すると処理を中断する（キャンセル）。実行中の外部ツールも停止する
    fn run(
        &self,
        request: JobRequest,
        on_event: impl FnMut(JobEvent) + 'static,
    ) -> impl Future<Output = Result<JobOutput, ServiceError>>;
}

/// 「キャッシュの削除」で消すものの種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheKind {
    /// 入力画面・完了画面のサムネイル
    Thumbnails,
    /// 作業中のもの（元動画の音声・ダウンロード中の映像・外部ツールの一時ファイル）
    Work,
    /// yt-dlp のキャッシュ
    YtDlp,
    /// deno（yt-dlp が使う JavaScript ランタイム）のキャッシュ
    Deno,
}

/// キャッシュの種類と大きさ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheEntry {
    pub kind: CacheKind,
    pub bytes: u64,
}

/// 処理の依頼内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRequest {
    /// 元動画の YouTube URL
    pub url: String,
    /// 差し替える音声ファイル。Web 版ではアップロードされたデータを扱うよう拡張する
    pub audio: PathBuf,
    pub options: JobOptions,
}

/// 処理の成果物。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobOutput {
    pub path: PathBuf,
    /// 完了画面に表示するサムネイル画像。作れなかった場合は `None`
    pub thumbnail: Option<PathBuf>,
    /// 完了画面で動画の周りに光をにじませる画像（シアターブラー）。作れなかった場合は `None`。
    /// 中央の 192 x 108 の部分を動画に重ね、周りの 96 の余白が光として外へ広がる
    pub glow: Option<PathBuf>,
}

/// 元動画の情報（入力画面での確認用）。解像度・fps は結合に使う映像のもの
#[derive(Debug, Clone, PartialEq)]
pub struct VideoPreview {
    pub title: String,
    pub channel: Option<String>,
    pub duration_secs: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    /// 入力画面のカードに出すサムネイル画像。取得できなかった場合は `None`
    pub thumbnail: Option<PathBuf>,
}

/// 差し替える音声の情報（入力画面での確認用）。
#[derive(Debug, Clone, PartialEq)]
pub struct AudioPreview {
    pub file_name: String,
    pub duration_secs: f64,
    pub size_bytes: u64,
    /// 推奨形式（48kHz / 24bit リニア PCM）との差異。処理を始める前に知らせるため解析時に求める
    pub warnings: Vec<JobWarning>,
    pub waveform: Waveform,
}

/// 試聴（位置合わせ画面）の重ね方。再生中にも変えられる。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PreviewMix {
    /// 音源をずらす量（出力の 48kHz での標本数）。正で音源を遅らせる
    pub offset_samples: i64,
    /// 混ぜ具合。0.0=元動画の音声だけ / 0.5=両方 / 1.0=音源だけ
    pub balance: f32,
    /// 元動画の音声を左へ、音源を右へ寄せるか
    pub split: bool,
    /// 音源に掛ける音量（ノーマライズの下げ幅。しないなら 1.0）
    pub audio_gain: f32,
}

/// 推定した、音源をずらす量。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OffsetEstimate {
    /// 出力の 48kHz での標本数。正で音源を遅らせ、負で早める
    pub samples: i64,
    /// 一致する位置が十分に際立っていたか。際立たなければ画面で「自信が低い」と知らせる
    pub confident: bool,
}

/// 波形の表示用データ。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Waveform {
    /// 区間ごとの振幅の最大（0.0〜1.0）
    pub peaks: Vec<f32>,
    /// 1秒あたりの区間数
    pub peaks_per_sec: u32,
}

impl Waveform {
    /// 波形の長さ（秒）
    pub fn duration_secs(&self) -> f64 {
        if self.peaks_per_sec == 0 {
            return 0.0;
        }
        self.peaks.len() as f64 / f64::from(self.peaks_per_sec)
    }
}

/// 処理の進行状況の通知。
#[derive(Debug, Clone, PartialEq)]
pub enum JobEvent {
    FetchingInfo,
    /// 結合に使う映像を決めた
    VideoSelected(VideoSummary),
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
    Warning(JobWarning),
}

/// 選ばれた映像の概要（表示用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoSummary {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub codec: Option<String>,
    /// "SDR" / "HDR10" / "HLG" など
    pub dynamic_range: Option<String>,
}

/// 外部ツールの用意・更新の進行状況。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolsEvent {
    Checking,
    /// これから取得するツール名（取得順）。全体の進捗の表示に使う
    Planned {
        names: Vec<String>,
    },
    /// `name` を取得中（"yt-dlp" / "ffmpeg" / "deno"）
    Downloading {
        name: String,
    },
    /// `name` のダウンロードの進捗（バイト数）。総量が分からなければ `None`
    Progress {
        name: String,
        downloaded: u64,
        total: Option<u64>,
    },
}

/// 外部ツールの用意・更新の結果。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ToolsReport {
    /// 取得・更新したツール名
    pub updated: Vec<String>,
    /// 更新を確認できず、配置済みの版で続行した場合の理由
    pub check_failed: Option<String>,
}

/// 処理の失敗。利用者向けの文言は UI 側（翻訳ファイル）で種類から組み立てるため、
/// ここには種類と詳細（技術的な原因）だけを持つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceError {
    pub kind: ErrorKind,
    /// 原因の詳細（外部ツールのエラー出力など）。そのまま文言に差し込む
    pub detail: String,
}

impl ServiceError {
    pub fn new(kind: ErrorKind, detail: impl ToString) -> Self {
        Self {
            kind,
            detail: detail.to_string(),
        }
    }
}

/// 処理の失敗の種類。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorKind {
    /// 実行中のプラットフォームに対応していない
    UnsupportedPlatform,
    /// 処理用の実行環境を起動できない
    Runtime,
    /// 外部ツールを用意できない（`dir` は配置先）
    ToolsUnavailable { dir: String },
    /// 動画の情報を取得できない
    VideoInfo,
    /// 音声ファイルを読めない
    AudioUnreadable,
    /// 音声ファイルとして解析できない
    AudioUnsupported,
    /// 出力先を用意できない
    OutputDir,
    /// 元動画の音声（位置合わせ用）を取得できない
    ReferenceAudio,
    /// 自動の位置合わせに失敗した（一致する位置を決めきれない場合は失敗ではない）
    Alignment,
    /// 試聴の音声を用意・再生できない
    Preview,
    /// 作成に失敗した
    Job,
    /// キャッシュの大きさを調べられない・削除できない
    Cache,
    /// 処理が異常終了した
    Crashed,
}

/// ログ向けの表示（利用者向けの文言は UI 側で組み立てる）
impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.detail)
    }
}

impl std::error::Error for ServiceError {}

/// 利用者が指定する処理オプション。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobOptions {
    /// 短辺 1440 未満の映像を 1440p へアップスケールするか
    pub upscale: bool,
    /// YouTube の再生音量（-14 LUFS）に合わせて音声を下げるか
    pub normalize: bool,
    /// 音源をずらす量（出力の 48kHz での標本数）。正で音源を遅らせ、負で早める
    pub audio_offset_samples: i64,
}

impl Default for JobOptions {
    fn default() -> Self {
        Self {
            upscale: false,
            normalize: true,
            audio_offset_samples: 0,
        }
    }
}

/// 処理は継続するが利用者に知らせるべき事項。利用者向けの文言は UI 側（翻訳ファイル）で組み立てる。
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 処理オプションの既定はアップスケールせずノーマライズし音源をずらさない() {
        let options = JobOptions::default();

        assert!(!options.upscale);
        assert!(options.normalize);
        assert_eq!(options.audio_offset_samples, 0);
    }

    #[test]
    fn 波形の長さは区間の数と1秒あたりの区間数から求める() {
        let waveform = Waveform {
            peaks: vec![0.0; 250],
            peaks_per_sec: 100,
        };

        assert_eq!(waveform.duration_secs(), 2.5);
        assert_eq!(Waveform::default().duration_secs(), 0.0);
    }
}
