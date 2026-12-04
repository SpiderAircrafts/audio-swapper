//! yt-dlp のメタデータ（`-J` 出力）の解釈と、最高品質の映像ストリーム選定。

use std::cmp::Ordering;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::binary::{Tool, Toolset};

/// 利用者環境から yt-dlp を隔離する共通引数。
///
/// 利用者の設定ファイル・PATH 上の JS ランタイムや ffmpeg が紛れ込むと環境ごとに
/// 挙動が変わるため、すべて無効化・明示する。
fn isolation_args(tools: &Toolset) -> Vec<OsString> {
    let mut deno = OsString::from("deno:");
    deno.push(tools.path(Tool::Deno));
    let mut args: Vec<OsString> = vec![
        "--ignore-config".into(),
        "--no-js-runtimes".into(),
        "--js-runtimes".into(),
        deno,
        // ffprobe も同じディレクトリから使わせるため、ファイルではなくディレクトリを渡す
        "--ffmpeg-location".into(),
        tools.dir().into(),
    ];
    if let Some(cache) = tools.cache_dir() {
        // 利用者が別に使っている yt-dlp のキャッシュ（ホーム）と混ざらないようにする
        args.extend(["--cache-dir".into(), cache.join("yt-dlp").into()]);
    }
    args
}

/// ダウンロードする動画の指定のしかた。
#[derive(Debug, Clone, Copy)]
pub enum DownloadSource<'a> {
    /// URL から動画情報を取得し直す
    Url(&'a str),
    /// 取得済みの動画情報（`-J` の出力を保存したファイル）を使う。動画情報の取得し直し
    /// （約3秒）と、取得直後に求められる待ち（約5秒。取得から時間がたっていれば無い）を省ける
    InfoJson(&'a Path),
}

/// 選んだフォーマットを `out_dir` へダウンロードする yt-dlp の引数を組み立てる。
///
/// 保存先は [`find_downloaded_file`] で探す。
pub fn download_args(
    tools: &Toolset,
    source: DownloadSource,
    format_id: &str,
    out_dir: &Path,
) -> Vec<OsString> {
    let mut args = isolation_args(tools);
    args.extend([
        "--no-playlist".into(),
        "-f".into(),
        format_id.into(),
        "-o".into(),
        output_template(out_dir).into(),
        // 進捗を1行ずつ、目印付きの固定書式で出力させる（parse_download_progress で読む）
        "--newline".into(),
        "--progress-template".into(),
        format!(
            "download:{PROGRESS_MARKER} %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s"
        )
        .into(),
    ]);
    match source {
        DownloadSource::Url(url) => args.push(url.into()),
        DownloadSource::InfoJson(path) => args.extend(["--load-info-json".into(), path.into()]),
    }
    args
}

/// [`download_args`] でダウンロードした映像ファイルを `out_dir` から探す。
///
/// 保存先パスを yt-dlp に出力させて受け取らないのは、Windows では yt-dlp の標準出力が
/// コンソールの文字コード（日本語環境では cp932）に固定され、PYTHONIOENCODING 等でも
/// 変えられないため。cp932 で表せない文字を含むパスが失われる。拡張子はフォーマット次第で
/// 事前に決まらないため、テンプレートのファイル名部分で探す
pub fn find_downloaded_file(out_dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(out_dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        // 途中ファイル（video.webm.part 等）は拡張子の前が "video.webm" になるため対象外になる
        .find(|path| path.is_file() && path.file_stem().is_some_and(|stem| stem == "video"))
}

/// 保存先の出力テンプレート。ディレクトリ部分の `%` は置換記法と解釈されないよう `%%` にする。
///
/// 非 UTF-8 のパス（Windows の不正なサロゲート等）は損失変換になるが、
/// `OsStr` のまま扱うには unsafe なバイト操作が必要になるため許容する
fn output_template(out_dir: &Path) -> PathBuf {
    let escaped = out_dir.to_string_lossy().replace('%', "%%");
    Path::new(&escaped).join("video.%(ext)s")
}

/// ダウンロードの進捗行の目印。yt-dlp の他の出力と区別するため、`--progress-template` で付ける
const PROGRESS_MARKER: &str = "AUDIOSWAPPER_PROGRESS";

/// yt-dlp のダウンロードの進捗。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded: u64,
    /// 総バイト数。事前に分からない場合は推定値、それも無ければ `None`
    pub total: Option<u64>,
}

/// [`download_args`] で出力させた進捗行を読み取る。進捗行でなければ `None`。
///
/// 行の書式は `目印 受信済み 総量 総量の推定値`（不明な値は "NA"）
pub fn parse_download_progress(line: &str) -> Option<DownloadProgress> {
    let mut fields = line.split_whitespace();
    if fields.next()? != PROGRESS_MARKER {
        return None;
    }
    let mut number = || fields.next().and_then(|v| v.parse::<u64>().ok());
    let downloaded = number()?;
    let total = number();
    let estimate = number();
    Some(DownloadProgress {
        downloaded,
        total: total.or(estimate),
    })
}

/// 動画情報（JSON）を取得する yt-dlp の引数を組み立てる。
pub fn info_args(tools: &Toolset, url: &str) -> Vec<OsString> {
    let mut args = isolation_args(tools);
    args.extend(["-J".into(), "--no-playlist".into(), url.into()]);
    args
}

/// `yt-dlp -J` が返す動画メタデータのうち、本アプリで使う項目。
#[derive(Debug, Clone, PartialEq)]
pub struct VideoInfo {
    pub id: String,
    pub title: String,
    /// チャンネル名。チャンネルを持たない投稿元では投稿者名
    pub channel: Option<String>,
    /// 動画の長さ（秒）
    pub duration: Option<f64>,
    pub formats: Vec<Format>,
    /// 代表のサムネイル画像の URL
    pub thumbnail: Option<String>,
    /// サムネイル画像の候補（大きさ違い・形式違い）
    pub thumbnails: Vec<Thumbnail>,
    /// 取得したそのままの内容（`-J` の出力）。ダウンロード時に yt-dlp へ渡して取得し直しを省く
    pub source_json: String,
}

/// サムネイル画像の候補。大きさは分からないこともある
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Thumbnail {
    pub url: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// 入力画面のカードに出すサムネイルの URL を選ぶ。
///
/// カードに小さく出すだけなので、16:9 で幅 320 以上のうち最も小さいものを選ぶ（4:3 の画像は
/// 上下に黒い帯が入るため使わない）。大きさの分かる候補が無ければ代表のサムネイルを使う
pub fn select_thumbnail(info: &VideoInfo) -> Option<&str> {
    info.thumbnails
        .iter()
        .filter(|t| match (t.width, t.height) {
            (Some(w), Some(h)) if h > 0 => {
                w >= 320 && (w as f32 / h as f32 - 16.0 / 9.0).abs() < 0.05
            }
            _ => false,
        })
        .min_by_key(|t| t.width)
        .map(|t| t.url.as_str())
        .or(info.thumbnail.as_deref())
}

/// `yt-dlp -J` の JSON のうち読み取る項目。
#[derive(Deserialize)]
struct RawVideoInfo {
    id: String,
    title: String,
    channel: Option<String>,
    uploader: Option<String>,
    duration: Option<f64>,
    formats: Vec<Format>,
    thumbnail: Option<String>,
    #[serde(default)]
    thumbnails: Vec<Thumbnail>,
}

/// `yt-dlp -J` の出力（JSON文字列）を解釈する。
pub fn parse_video_info(json: &str) -> Result<VideoInfo, serde_json::Error> {
    let raw: RawVideoInfo = serde_json::from_str(json)?;
    Ok(VideoInfo {
        id: raw.id,
        title: raw.title,
        // YouTube 以外（yt-dlp の対応サイト）ではチャンネル名が無く、投稿者名のみのことがある
        channel: raw.channel.or(raw.uploader),
        duration: raw.duration,
        formats: raw.formats,
        thumbnail: raw.thumbnail,
        thumbnails: raw.thumbnails,
        source_json: json.to_string(),
    })
}

/// yt-dlp が返す `formats` 配列の1要素。選定に必要な項目のみ保持する。
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Format {
    pub format_id: String,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    /// 総ビットレート（kbps）
    pub tbr: Option<f64>,
    /// "https"（DASH） / "m3u8_native"（HLS） など
    pub protocol: Option<String>,
    /// "SDR" / "HDR10" / "HLG" など
    pub dynamic_range: Option<String>,
}

/// 選定結果。
#[derive(Debug, PartialEq)]
pub struct SelectedVideo<'a> {
    pub format: &'a Format,
    pub source: StreamSource,
}

/// 選ばれた映像ストリームの種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamSource {
    /// 映像のみのストリーム（通常はこちらが選ばれる）
    VideoOnly,
    /// 映像・音声一体型のストリーム。映像のみが一つも無い場合のフォールバックで、
    /// 結合時は映像トラックだけを使う。低画質（360p 等）であることが多いため利用者へ警告する
    Muxed,
}

/// `formats` から結合に使う最高品質の映像ストリームを選ぶ。
pub fn select_best_video(formats: &[Format]) -> Option<SelectedVideo<'_>> {
    let best_of = |source: StreamSource| {
        formats
            .iter()
            .filter(|f| match source {
                StreamSource::VideoOnly => f.is_video_only(),
                StreamSource::Muxed => f.has_video(),
            })
            .max_by(|a, b| compare_quality(a, b))
            .map(|format| SelectedVideo { format, source })
    };
    best_of(StreamSource::VideoOnly).or_else(|| best_of(StreamSource::Muxed))
}

/// `formats` から、位置合わせに使う元動画の音声のストリームを選ぶ。
///
/// 音声のみのストリームがあれば、位置合わせの精度のため最もビットレートの高いものを選ぶ。
/// 無ければ映像・音声一体型のうち、ダウンロードの量が少ない最もビットレートの低いものを選ぶ。
/// 音声を含むストリームが無ければ（無音の動画など）`None`
pub fn select_audio(formats: &[Format]) -> Option<&Format> {
    let tbr = |f: &&Format| f.tbr.unwrap_or(0.0);
    let audio_only = formats.iter().filter(|f| f.has_audio() && !f.has_video());
    if let Some(best) = audio_only.max_by(|a, b| tbr(a).total_cmp(&tbr(b))) {
        return Some(best);
    }
    formats
        .iter()
        .filter(|f| f.has_audio())
        .min_by(|a, b| tbr(a).total_cmp(&tbr(b)))
}

/// 映像品質の比較。`Greater` なら `a` の方が優先される。
fn compare_quality(a: &Format, b: &Format) -> Ordering {
    (a.short_side(), a.is_hdr(), a.codec_rank())
        .cmp(&(b.short_side(), b.is_hdr(), b.codec_rank()))
        .then_with(|| a.fps.unwrap_or(0.0).total_cmp(&b.fps.unwrap_or(0.0)))
        // HLS は断片的な取得でダウンロードが遅く、tbr も DASH と比較できないため後回しにする
        .then_with(|| b.is_hls().cmp(&a.is_hls()))
        .then_with(|| a.tbr.unwrap_or(0.0).total_cmp(&b.tbr.unwrap_or(0.0)))
}

/// 映像コーデックの優先度。宣言順に優先度が高くなる（派生した `Ord` を比較に使う）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum CodecRank {
    Unknown,
    H264,
    Vp9,
    Av1,
}

impl Format {
    fn has_video(&self) -> bool {
        self.vcodec.as_deref() != Some("none")
    }

    /// acodec 欠落は音声なしとみなす。音声が無いものを選ぶと復号に失敗するため
    fn has_audio(&self) -> bool {
        matches!(self.acodec.as_deref(), Some(c) if c != "none")
    }

    /// 解像度の比較に使う短辺の長さ。片方しか分からない場合はその値を使い、両方欠落なら 0。
    fn short_side(&self) -> u32 {
        match (self.width, self.height) {
            (Some(w), Some(h)) => w.min(h),
            (Some(v), None) | (None, Some(v)) => v,
            (None, None) => 0,
        }
    }

    /// dynamic_range 欠落は SDR とみなす。判別できない映像を HDR 前提の 10bit 処理へ回さないため
    fn is_hdr(&self) -> bool {
        matches!(self.dynamic_range.as_deref(), Some(r) if r != "SDR")
    }

    fn codec_rank(&self) -> CodecRank {
        match self.vcodec.as_deref() {
            Some(c) if c.starts_with("av01") => CodecRank::Av1,
            Some(c) if c.starts_with("vp9") || c.starts_with("vp09") => CodecRank::Vp9,
            Some(c) if c.starts_with("avc1") => CodecRank::H264,
            _ => CodecRank::Unknown,
        }
    }

    fn is_hls(&self) -> bool {
        self.protocol
            .as_deref()
            .is_some_and(|p| p.starts_with("m3u8"))
    }

    fn is_video_only(&self) -> bool {
        // acodec 欠落を一体型扱いにしないのは、音声は差し替えるため誤判定しても
        // 実害が無い一方、一体型扱いにすると高画質ストリームを取りこぼし得るため
        self.has_video() && matches!(self.acodec.as_deref(), None | Some("none"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video_only(id: &str) -> Format {
        Format {
            format_id: id.to_string(),
            vcodec: Some("vp9".to_string()),
            acodec: Some("none".to_string()),
            width: Some(1920),
            height: Some(1080),
            ..Default::default()
        }
    }

    #[test]
    fn 映像のみのフォーマットが一つならそれを選ぶ() {
        let formats = vec![video_only("303")];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "303");
    }

    #[test]
    fn フォーマットが空ならnoneを返す() {
        assert_eq!(select_best_video(&[]), None);
    }

    fn audio_only(id: &str) -> Format {
        Format {
            format_id: id.to_string(),
            vcodec: Some("none".to_string()),
            acodec: Some("opus".to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn 音声のみのフォーマットは選ばない() {
        let formats = vec![audio_only("251"), video_only("303")];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "303");
    }

    #[test]
    fn ストーリーボードは選ばない() {
        // ストーリーボード（サムネイル画像列）は vcodec / acodec ともに "none" で返る
        let storyboard = Format {
            format_id: "sb0".to_string(),
            vcodec: Some("none".to_string()),
            acodec: Some("none".to_string()),
            width: Some(320),
            height: Some(180),
            ..Default::default()
        };

        assert_eq!(select_best_video(&[storyboard]), None);
    }

    #[test]
    fn 音声のみしか無ければnoneを返す() {
        assert_eq!(select_best_video(&[audio_only("251")]), None);
    }

    fn muxed(id: &str) -> Format {
        Format {
            format_id: id.to_string(),
            vcodec: Some("avc1.42001E".to_string()),
            acodec: Some("mp4a.40.2".to_string()),
            width: Some(640),
            height: Some(360),
            ..Default::default()
        }
    }

    #[test]
    fn 映像音声一体型より映像のみを優先する() {
        let formats = vec![muxed("18"), video_only("303")];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "303");
        assert_eq!(selected.source, StreamSource::VideoOnly);
    }

    #[test]
    fn 映像のみが無ければ一体型をフォールバックとして選ぶ() {
        let formats = vec![audio_only("251"), muxed("18")];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "18");
        assert_eq!(selected.source, StreamSource::Muxed);
    }

    #[test]
    fn acodecが欠落したフォーマットは映像のみとして扱う() {
        let missing_acodec = Format {
            acodec: None,
            ..video_only("303")
        };
        let formats = vec![muxed("18"), missing_acodec];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "303");
        assert_eq!(selected.source, StreamSource::VideoOnly);
    }

    fn sized(id: &str, width: u32, height: u32) -> Format {
        Format {
            width: Some(width),
            height: Some(height),
            ..video_only(id)
        }
    }

    #[test]
    fn 解像度が高いものを選ぶ() {
        let formats = vec![sized("303", 1920, 1080), sized("308", 2560, 1440)];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "308");
    }

    #[test]
    fn 解像度は短辺で比較する() {
        // 縦長動画は height が大きくなるが、YouTube の画質区分（1080p 等）は短辺で決まる
        let portrait_1080p = sized("portrait", 1080, 1920);
        let landscape_1440p = sized("landscape", 2560, 1440);
        let formats = vec![portrait_1080p, landscape_1440p];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "landscape");
    }

    #[test]
    fn 解像度が不明なフォーマットは最も低い解像度として扱う() {
        let unknown = Format {
            width: None,
            height: None,
            ..video_only("unknown")
        };
        let formats = vec![unknown, sized("160", 256, 144)];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "160");
    }

    fn with_range(id: &str, dynamic_range: &str) -> Format {
        Format {
            dynamic_range: Some(dynamic_range.to_string()),
            ..video_only(id)
        }
    }

    #[test]
    fn 同じ解像度ならhdrをsdrより優先する() {
        let formats = vec![with_range("337", "HDR10"), with_range("315", "SDR")];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "337");
    }

    #[test]
    fn hdrより解像度を優先する() {
        let hdr_1440p = Format {
            width: Some(2560),
            height: Some(1440),
            ..with_range("336", "HDR10")
        };
        let sdr_2160p = Format {
            width: Some(3840),
            height: Some(2160),
            ..with_range("315", "SDR")
        };
        let formats = vec![sdr_2160p, hdr_1440p];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "315");
    }

    fn with_codec(id: &str, vcodec: &str) -> Format {
        Format {
            vcodec: Some(vcodec.to_string()),
            ..video_only(id)
        }
    }

    #[test]
    fn 同じ解像度ならav1をvp9より優先する() {
        let formats = vec![with_codec("699", "av01.0.09M.08"), with_codec("303", "vp9")];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "699");
    }

    #[test]
    fn 同じ解像度ならvp9をh264より優先する() {
        // VP9 は "vp9" / "vp9.2" / "vp09.00.41.08" のように表記が揺れる
        let formats = vec![
            with_codec("617", "vp09.00.41.08"),
            with_codec("299", "avc1.64002A"),
        ];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "617");
    }

    #[test]
    fn 同じ解像度ならh264を未知のコーデックより優先する() {
        let formats = vec![
            with_codec("299", "avc1.64002A"),
            with_codec("hevc", "hev1.1.6.L120.90"),
        ];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "299");
    }

    fn with_fps(id: &str, fps: f64) -> Format {
        Format {
            fps: Some(fps),
            ..video_only(id)
        }
    }

    #[test]
    fn 解像度とコーデックが同じならフレームレートが高いものを優先する() {
        let formats = vec![with_fps("303", 60.0), with_fps("248", 30.0)];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "303");
    }

    fn delivered(id: &str, protocol: &str, tbr: f64) -> Format {
        Format {
            protocol: Some(protocol.to_string()),
            tbr: Some(tbr),
            ..video_only(id)
        }
    }

    #[test]
    fn 他の条件が同じならhlsよりdashを優先する() {
        // HLS の tbr はマニフェスト上のピーク値で、DASH の平均値より大きく出るため
        // tbr だけで比べると HLS が選ばれてしまう
        let formats = vec![
            delivered("303", "https", 3081.8),
            delivered("617", "m3u8_native", 7689.9),
        ];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "303");
    }

    #[test]
    fn 他の条件が同じならビットレートが高いものを優先する() {
        let formats = vec![
            delivered("high", "https", 6000.0),
            delivered("low", "https", 3000.0),
        ];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "high");
    }

    #[test]
    fn 一体型にフォールバックする場合も最高品質のものを選ぶ() {
        let muxed_720p = Format {
            width: Some(1280),
            height: Some(720),
            ..muxed("22")
        };
        let formats = vec![muxed("18"), muxed_720p];

        let selected = select_best_video(&formats).unwrap();

        assert_eq!(selected.format.format_id, "22");
        assert_eq!(selected.source, StreamSource::Muxed);
    }

    /// 実際の `yt-dlp -J` 出力から選定に必要な項目だけを残したもの（URL 等は除去済み）
    const FIXTURE_4K60_HDR: &str = include_str!("../tests/fixtures/ytdlp/4k60_hdr.json");

    #[test]
    fn ytdlpのjsonから動画情報を読み込める() {
        let info = parse_video_info(FIXTURE_4K60_HDR).unwrap();

        assert_eq!(info.id, "LXb3EKWsInQ");
        assert_eq!(info.duration, Some(314.0));
        assert_eq!(info.formats.len(), 72);
    }

    #[test]
    fn 実際の4k_hdr動画では2160pのhdr_av1を選ぶ() {
        let info = parse_video_info(FIXTURE_4K60_HDR).unwrap();

        let selected = select_best_video(&info.formats).unwrap();

        assert_eq!(selected.format.format_id, "701");
        assert_eq!(selected.source, StreamSource::VideoOnly);
    }

    fn strings(args: &[std::ffi::OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    const URL: &str = "https://www.youtube.com/watch?v=xxxxxxxxxxx";

    #[test]
    fn 動画情報取得では利用者環境の設定を無視し配置済みのツールだけを使う() {
        // 利用者の yt-dlp 設定ファイルや PATH 上の JS ランタイムが紛れ込むと
        // 環境ごとに挙動が変わるため、すべて明示して隔離する
        let tools = Toolset::new("bin");

        let args = strings(&info_args(&tools, URL));

        let deno = format!("deno:{}", tools.path(Tool::Deno).display());
        #[rustfmt::skip]
        let expected = [
            "--ignore-config",
            "--no-js-runtimes", "--js-runtimes", deno.as_str(),
            "--ffmpeg-location", "bin",
            "-J", "--no-playlist",
            URL,
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn 映像のダウンロードでは選んだフォーマットを指定先に保存し進捗を出力させる() {
        let tools = Toolset::new("bin");
        let out_dir = std::path::Path::new("work");

        let args = strings(&download_args(
            &tools,
            DownloadSource::Url(URL),
            "701",
            out_dir,
        ));

        let deno = format!("deno:{}", tools.path(Tool::Deno).display());
        let template = format!("{}", out_dir.join("video.%(ext)s").display());
        #[rustfmt::skip]
        let expected = [
            "--ignore-config",
            "--no-js-runtimes", "--js-runtimes", deno.as_str(),
            "--ffmpeg-location", "bin",
            "--no-playlist",
            "-f", "701",
            "-o", template.as_str(),
            // 進捗を1行ずつ、目印付きの固定書式で出力させる
            "--newline",
            "--progress-template",
            "download:AUDIOSWAPPER_PROGRESS %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s",
            URL,
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn 取得済みの動画情報があればそれを渡し_取得し直しを省く() {
        // 動画情報の取得し直し（約3秒）と、取得直後に求められる待ち（約5秒）を省くため
        let tools = Toolset::new("bin");
        let info = std::path::Path::new("work/info.json");

        let args = strings(&download_args(
            &tools,
            DownloadSource::InfoJson(info),
            "701",
            std::path::Path::new("work"),
        ));

        let info = info.display().to_string();
        assert!(
            args.windows(2)
                .any(|w| w == ["--load-info-json", info.as_str()]),
            "{args:?}"
        );
        assert!(!args.contains(&URL.to_string()), "{args:?}");
    }

    #[test]
    fn 動画情報は取得したそのままの内容も持つ() {
        // ダウンロード時に yt-dlp へそのまま渡すため
        let json = r#"{"id": "x", "title": "t", "formats": []}"#;

        let info = parse_video_info(json).unwrap();

        assert_eq!(info.source_json, json);
    }

    #[test]
    fn 保存先のパスに含まれる百分率記号はテンプレート記法として解釈させない() {
        // yt-dlp の出力テンプレートでは % が置換記法の開始になるため %% へエスケープする
        let tools = Toolset::new("bin");
        let out_dir = std::path::Path::new("100%_work");

        let args = strings(&download_args(
            &tools,
            DownloadSource::Url(URL),
            "701",
            out_dir,
        ));

        let expected = format!(
            "{}",
            std::path::Path::new("100%%_work")
                .join("video.%(ext)s")
                .display()
        );
        assert!(args.contains(&expected), "{args:?}");
    }

    #[test]
    fn 作業ディレクトリに保存された映像ファイルを見つける() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("video.webm"), b"").unwrap();

        assert_eq!(
            find_downloaded_file(dir.path()),
            Some(dir.path().join("video.webm"))
        );
    }

    #[test]
    fn ダウンロード途中のファイルは対象にしない() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("video.webm.part"), b"").unwrap();
        std::fs::write(dir.path().join("video.webm.ytdl"), b"").unwrap();

        assert_eq!(find_downloaded_file(dir.path()), None);
    }

    #[test]
    fn 動画情報からチャンネル名を読み取る() {
        let json = r#"{"id": "x", "title": "t", "channel": "Tokyo Motion", "uploader": "tokyo_motion", "formats": []}"#;

        let info = parse_video_info(json).unwrap();

        assert_eq!(info.channel.as_deref(), Some("Tokyo Motion"));
    }

    #[test]
    fn チャンネル名が無ければ投稿者名を使う() {
        let json = r#"{"id": "x", "title": "t", "uploader": "uploader name", "formats": []}"#;

        let info = parse_video_info(json).unwrap();

        assert_eq!(info.channel.as_deref(), Some("uploader name"));
    }

    #[test]
    fn ダウンロードの進捗行から受信済みと総バイト数を読み取る() {
        // 実際の yt-dlp の出力（--progress-template で書式を指定したもの）
        let progress = parse_download_progress("AUDIOSWAPPER_PROGRESS 1024 10007170 NA");

        assert_eq!(
            progress,
            Some(DownloadProgress {
                downloaded: 1024,
                total: Some(10_007_170),
            })
        );
    }

    #[test]
    fn 総バイト数が不明なら推定値を使う() {
        // DASH の分割配信などでは総量が事前に分からず、推定値だけが出る
        let progress = parse_download_progress("AUDIOSWAPPER_PROGRESS 2048 NA 50000");

        assert_eq!(progress.unwrap().total, Some(50_000));
    }

    #[test]
    fn 総バイト数も推定値も不明なら総量なしとする() {
        let progress = parse_download_progress("AUDIOSWAPPER_PROGRESS 2048 NA NA");

        assert_eq!(progress.unwrap().total, None);
    }

    #[test]
    fn 進捗行以外は無視する() {
        assert_eq!(
            parse_download_progress("[download] Destination: C:/work/video.webm"),
            None
        );
    }

    fn with_tbr(format: Format, tbr: f64) -> Format {
        Format {
            tbr: Some(tbr),
            ..format
        }
    }

    #[test]
    fn 元動画の音声には音声のみのストリームのうちビットレートが最も高いものを選ぶ() {
        // 位置合わせの精度のため、元動画の音声はなるべく劣化の少ないものを使う
        let formats = vec![
            with_tbr(audio_only("249"), 50.0),
            with_tbr(audio_only("251"), 130.0),
            with_tbr(audio_only("140"), 129.0),
            video_only("303"),
        ];

        assert_eq!(select_audio(&formats).unwrap().format_id, "251");
    }

    #[test]
    fn 音声のみのストリームが無ければ一体型のうち最も小さいものから元動画の音声を取る() {
        // 一体型は映像も含むため、ダウンロードの量が少ないものを選ぶ
        let formats = vec![
            with_tbr(muxed("96"), 4000.0),
            with_tbr(muxed("91"), 200.0),
            video_only("303"),
        ];

        assert_eq!(select_audio(&formats).unwrap().format_id, "91");
    }

    #[test]
    fn 音声を含むストリームが無ければ元動画の音声は取れない() {
        let silent = Format {
            acodec: None,
            ..video_only("303")
        };

        assert_eq!(select_audio(&[video_only("299"), silent]), None);
    }

    fn thumbnail(url: &str, size: Option<(u32, u32)>) -> Thumbnail {
        Thumbnail {
            url: url.to_string(),
            width: size.map(|s| s.0),
            height: size.map(|s| s.1),
        }
    }

    #[test]
    fn 入力画面のサムネイルには16対9で幅320以上のうち最も小さいものを選ぶ() {
        // カードに小さく出すだけなので、大きな画像はダウンロードしない。
        // 4:3 の画像は上下に黒い帯が入るため使わない
        let info = VideoInfo {
            thumbnails: vec![
                thumbnail("t168.jpg", Some((168, 94))),
                thumbnail("t336.jpg", Some((336, 188))),
                thumbnail("hq.jpg", Some((480, 360))),
                thumbnail("t720.webp", None),
                thumbnail("t1280.jpg", Some((1280, 720))),
            ],
            thumbnail: Some("max.jpg".into()),
            ..parse_video_info(r#"{"id": "x", "title": "t", "formats": []}"#).unwrap()
        };

        assert_eq!(select_thumbnail(&info), Some("t336.jpg"));
    }

    #[test]
    fn 大きさの分かるサムネイルが無ければ代表のサムネイルを使う() {
        let info = VideoInfo {
            thumbnails: vec![thumbnail("a.webp", None)],
            thumbnail: Some("max.jpg".into()),
            ..parse_video_info(r#"{"id": "x", "title": "t", "formats": []}"#).unwrap()
        };

        assert_eq!(select_thumbnail(&info), Some("max.jpg"));
    }

    #[test]
    fn 動画情報からサムネイルの一覧を読み取る() {
        let json = r#"{"id": "x", "title": "t", "formats": [],
            "thumbnail": "https://i.ytimg.com/vi/x/maxresdefault.jpg",
            "thumbnails": [{"url": "https://i.ytimg.com/vi/x/a.jpg", "width": 336, "height": 188},
                           {"url": "https://i.ytimg.com/vi_webp/x/b.webp", "preference": 0}]}"#;

        let info = parse_video_info(json).unwrap();

        assert_eq!(
            info.thumbnail.as_deref(),
            Some("https://i.ytimg.com/vi/x/maxresdefault.jpg")
        );
        assert_eq!(
            info.thumbnails,
            vec![
                thumbnail("https://i.ytimg.com/vi/x/a.jpg", Some((336, 188))),
                thumbnail("https://i.ytimg.com/vi_webp/x/b.webp", None),
            ]
        );
    }

    #[test]
    fn キャッシュの置き場所を指定するとyt_dlpのキャッシュをその中に置く() {
        // 利用者が別に使っている yt-dlp のキャッシュと混ざらないようにする
        let tools = Toolset::new("bin").with_work_dirs("tmp", "cache");

        let args = strings(&info_args(&tools, URL));

        let cache = std::path::Path::new("cache")
            .join("yt-dlp")
            .display()
            .to_string();
        assert!(
            args.windows(2)
                .any(|w| w == ["--cache-dir", cache.as_str()]),
            "{args:?}"
        );
    }
}
