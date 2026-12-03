//! 進捗の表示。
//!
//! 実際の進捗をそのまま表示すると、終盤で長く止まって見えるなど利用者の苛立ちにつながるため、
//! 序盤をゆっくり・終盤を速く進める補正をかけ、表示が後戻りしないようにする。

use audio_swapper_service::{JobEvent, JobOptions, ToolsEvent};

/// 補正の強さ。大きいほど序盤がゆっくりになる
const CURVE_EXPONENT: f64 = 1.8;

/// 実際の進捗（0.0〜1.0）を、表示用に補正する（序盤ゆっくり・終盤速く）。
pub fn perceived(actual: f64) -> f64 {
    actual.clamp(0.0, 1.0).powf(CURVE_EXPONENT)
}

/// 表示中の進捗。補正をかけ、後戻りしないようにする
#[derive(Debug, Default, Clone, Copy)]
pub struct ProgressDisplay {
    shown: f64,
}

impl ProgressDisplay {
    /// 実際の進捗を受け取り、表示する値（0.0〜1.0）を返す。
    /// 段階の切り替わり等で実際の値が下がっても、表示は前回の値を下回らない
    pub fn update(&mut self, actual: f64) -> f64 {
        self.shown = self.shown.max(perceived(actual));
        self.shown
    }
}

/// 作成中画面の全体の進捗。各段階（情報取得・ダウンロード・解析・音量測定・結合）を
/// 所要時間の目安に応じた重みで1本にまとめる
#[derive(Debug, Clone)]
pub struct JobProgress {
    /// 各段階の重み（合計 1.0）。並びは [`JobProgress::stage_of`] の段階番号に対応
    weights: [f64; 5],
    stage: usize,
    within: f64,
    display: ProgressDisplay,
}

impl JobProgress {
    pub fn new(options: &JobOptions) -> Self {
        // 無劣化コピーはダウンロードが大半を占め、アップスケールは再エンコードする結合が大半を占める
        let mut weights = if options.upscale {
            [0.03, 0.25, 0.02, 0.05, 0.65]
        } else {
            [0.05, 0.60, 0.05, 0.10, 0.20]
        };
        if !options.normalize {
            weights[3] = 0.0;
        }
        let total: f64 = weights.iter().sum();
        Self {
            weights: weights.map(|w| w / total),
            stage: 0,
            within: 0.0,
            display: ProgressDisplay::default(),
        }
    }

    /// 進行状況の通知を反映し、表示する値（補正済み、0.0〜1.0）を返す
    pub fn apply(&mut self, event: &JobEvent) -> f64 {
        if let Some((stage, within)) = Self::stage_of(event)
            && stage >= self.stage
        {
            self.stage = stage;
            self.within = within.clamp(0.0, 1.0);
        }
        self.display.update(self.actual())
    }

    /// 補正前の実際の進捗
    pub fn actual(&self) -> f64 {
        let done: f64 = self.weights[..self.stage].iter().sum();
        (done + self.weights[self.stage] * self.within).min(1.0)
    }

    pub fn weights(&self) -> &[f64; 5] {
        &self.weights
    }

    /// 通知が示す段階番号と、その段階の中での進み具合
    fn stage_of(event: &JobEvent) -> Option<(usize, f64)> {
        match event {
            JobEvent::FetchingInfo => Some((0, 0.0)),
            JobEvent::Downloading { fraction } => Some((1, fraction.unwrap_or(0.0))),
            JobEvent::Analyzing => Some((2, 0.0)),
            JobEvent::MeasuringLoudness => Some((3, 0.0)),
            JobEvent::Muxing { fraction } => Some((4, *fraction)),
            JobEvent::VideoSelected(_) | JobEvent::Warning(_) => None,
        }
    }
}

/// 準備中画面（外部ツールの取得）の全体の進捗。
///
/// 取得予定の各ツールを、配布物の大きさの目安で重み付けして1本にまとめる。総量は
/// 各ツールの受信が始まるまで分からないため、事前に分かる目安を使う
#[derive(Debug, Default, Clone)]
pub struct ToolsProgress {
    /// 取得予定のツール名と重み（大きさの目安）
    planned: Vec<(String, f64)>,
    /// ツールごとの受信の割合
    received: Vec<(String, f64)>,
    display: ProgressDisplay,
}

impl ToolsProgress {
    /// 進行状況の通知を反映し、表示する値（補正済み、0.0〜1.0）を返す
    pub fn apply(&mut self, event: &ToolsEvent) -> f64 {
        match event {
            ToolsEvent::Planned { names } => {
                self.planned = names
                    .iter()
                    .map(|n| (n.clone(), approximate_size_mb(n)))
                    .collect();
                self.received.clear();
            }
            ToolsEvent::Progress {
                name,
                downloaded,
                total,
            } => {
                let fraction = match total {
                    Some(total) if *total > 0 => (*downloaded as f64 / *total as f64).min(1.0),
                    _ => 0.0,
                };
                self.received.retain(|(n, _)| n != name);
                self.received.push((name.clone(), fraction));
            }
            ToolsEvent::Checking | ToolsEvent::Downloading { .. } => {}
        }
        self.display.update(self.actual())
    }

    /// 補正前の実際の進捗
    pub fn actual(&self) -> f64 {
        let total: f64 = self.planned.iter().map(|(_, w)| w).sum();
        if total <= 0.0 {
            return 0.0;
        }
        let done: f64 = self
            .planned
            .iter()
            .map(|(name, weight)| {
                let fraction = self
                    .received
                    .iter()
                    .find(|(n, _)| n == name)
                    .map_or(0.0, |(_, f)| *f);
                weight * fraction
            })
            .sum();
        (done / total).min(1.0)
    }
}

/// 配布物の大きさの目安（MB）。所要時間の比を表すだけなので概算でよい
fn approximate_size_mb(name: &str) -> f64 {
    match name {
        "yt-dlp" => 22.0,
        "ffmpeg" => 196.0,
        "deno" => 40.0,
        _ => 50.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 補正後も0は0で1は1になる() {
        assert_eq!(perceived(0.0), 0.0);
        assert_eq!(perceived(1.0), 1.0);
    }

    #[test]
    fn 補正後の値は実際の進捗に対して単調に増える() {
        let values: Vec<f64> = (0..=100).map(|i| perceived(i as f64 / 100.0)).collect();

        assert!(values.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn 前半は実際の進捗より遅く進む() {
        assert!(perceived(0.5) < 0.5);
        assert!(perceived(0.2) < 0.2);
    }

    #[test]
    fn 範囲外の値は0から1に収める() {
        assert_eq!(perceived(-0.1), 0.0);
        assert_eq!(perceived(1.2), 1.0);
    }

    #[test]
    fn 表示は後戻りしない() {
        let mut display = ProgressDisplay::default();

        let first = display.update(0.6);
        let second = display.update(0.4);

        assert!(first > 0.0);
        assert_eq!(second, first);
    }

    fn approx(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn 作成中の全体の進捗は各段階の重みで1本にまとめる() {
        let mut job = JobProgress::new(&JobOptions::default());

        job.apply(&JobEvent::Downloading {
            fraction: Some(0.5),
        });

        // ダウンロードより前（情報取得）は完了扱い、ダウンロードは半分
        let weights = job.weights();
        assert!(approx(job.actual(), weights[0] + weights[1] * 0.5));
    }

    #[test]
    fn 次の段階へ進むと前の段階は完了扱いになる() {
        let mut job = JobProgress::new(&JobOptions::default());
        job.apply(&JobEvent::Downloading {
            fraction: Some(0.3),
        });

        job.apply(&JobEvent::Analyzing);

        let weights = job.weights();
        assert!(approx(job.actual(), weights[0] + weights[1]));
    }

    #[test]
    fn 結合が終われば全体も完了になる() {
        let mut job = JobProgress::new(&JobOptions::default());

        job.apply(&JobEvent::Muxing { fraction: 1.0 });

        assert!(approx(job.actual(), 1.0));
    }

    #[test]
    fn アップスケールでは再エンコードする結合の重みを大きくする() {
        let copy = JobProgress::new(&JobOptions::default());
        let upscale = JobProgress::new(&JobOptions {
            upscale: true,
            ..Default::default()
        });

        assert!(upscale.weights()[4] > copy.weights()[4]);
    }

    fn planned(names: &[&str]) -> ToolsEvent {
        ToolsEvent::Planned {
            names: names.iter().map(|n| n.to_string()).collect(),
        }
    }

    fn progress(name: &str, downloaded: u64, total: u64) -> ToolsEvent {
        ToolsEvent::Progress {
            name: name.into(),
            downloaded,
            total: Some(total),
        }
    }

    #[test]
    fn 準備中の全体の進捗は取得予定の各ツールの大きさの目安で重み付けする() {
        // ffmpeg（約 200MB）は yt-dlp（約 20MB）よりずっと時間がかかる
        let mut tools = ToolsProgress::default();
        tools.apply(&planned(&["yt-dlp", "ffmpeg"]));

        tools.apply(&progress("yt-dlp", 10, 10));
        let after_ytdlp = tools.actual();

        assert!(after_ytdlp > 0.0 && after_ytdlp < 0.2, "{after_ytdlp}");
    }

    #[test]
    fn 取得予定のツールをすべて受信すれば全体も完了になる() {
        let mut tools = ToolsProgress::default();
        tools.apply(&planned(&["yt-dlp", "deno"]));

        tools.apply(&progress("yt-dlp", 10, 10));
        tools.apply(&progress("deno", 40, 40));

        assert!(approx(tools.actual(), 1.0));
    }

    #[test]
    fn 受信中のツールは受信済みバイト数の割合だけ進める() {
        let mut tools = ToolsProgress::default();
        tools.apply(&planned(&["deno"]));

        tools.apply(&progress("deno", 10, 40));

        assert!(approx(tools.actual(), 0.25));
    }
}
