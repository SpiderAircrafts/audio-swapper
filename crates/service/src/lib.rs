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

    /// 音源を差し替えた動画を作る。
    ///
    /// 返された Future を破棄すると処理を中断する（キャンセル）。実行中の外部ツールも停止する
    fn run(
        &self,
        request: JobRequest,
        on_event: impl FnMut(JobEvent) + 'static,
    ) -> impl Future<Output = Result<JobOutput, ServiceError>>;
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
}

/// 差し替える音声の情報（入力画面での確認用）。
#[derive(Debug, Clone, PartialEq)]
pub struct AudioPreview {
    pub file_name: String,
    pub duration_secs: f64,
    pub size_bytes: u64,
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
    /// 作成に失敗した
    Job,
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
///
/// 文面はデスクトップ版の画面の表記（英数字と日本語の間に空白を入れない）に合わせる。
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
                "音声のサンプルレートが{actual}Hzです。48kHzへ変換します"
            ),
            JobWarning::BitDepth { actual } => write!(
                f,
                "音声が{actual}bitです。24bitへ変換しますが、失われた階調は戻りません"
            ),
            JobWarning::FloatSamples { normalized: true } => f.write_str(
                "音声が浮動小数点PCMです。0dBFSを超える部分はノーマライズで音割れを防ぎます",
            ),
            JobWarning::FloatSamples { normalized: false } => f.write_str(
                "音声が浮動小数点PCMです。0dBFSを超える部分は24bit変換で音割れする恐れがあります",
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
        // デスクトップ版の画面の表記に合わせ、英数字と日本語の間に空白を入れない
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
            "音声のサンプルレートが44100Hzです。48kHzへ変換します"
        );
        assert_eq!(
            JobWarning::BitDepth { actual: 16 }.to_string(),
            "音声が16bitです。24bitへ変換しますが、失われた階調は戻りません"
        );
    }

    #[test]
    fn 浮動小数点pcmの警告はノーマライズの有無で音割れへの言及を変える() {
        assert_eq!(
            JobWarning::FloatSamples { normalized: true }.to_string(),
            "音声が浮動小数点PCMです。0dBFSを超える部分はノーマライズで音割れを防ぎます"
        );
        assert_eq!(
            JobWarning::FloatSamples { normalized: false }.to_string(),
            "音声が浮動小数点PCMです。0dBFSを超える部分は24bit変換で音割れする恐れがあります"
        );
    }
}
