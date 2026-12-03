//! 外部バイナリの取得・更新の判定と実行。
//!
//! 更新方針: 毎回 yt-dlp の版を確認し、変わっていれば取得し直す。そのときに限り
//! ffmpeg / deno の版も確認し、変わっているものだけ取得し直す。YouTube の仕様変更で
//! 動かなくなるのは主に yt-dlp で、ffmpeg（約 200MB）を毎回確認・取得するのは過剰なため。

use std::collections::BTreeMap;
use std::future::Future;
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::extract::{ExtractError, extract_files};
use super::{Asset, AssetKind, Package, ReleaseAssets, expected_sha256};
use crate::binary::{Tool, Toolset};

/// 取得・更新のエラー。
#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("ダウンロードに失敗しました: {0}")]
    Http(String),
    #[error("ファイルを読み書きできません: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Extract(#[from] ExtractError),
    #[error("{url} に {file} のチェックサムが見つかりません")]
    ChecksumNotFound { url: String, file: String },
    #[error("{file} のチェックサムが一致しません（改ざんまたは破損の恐れ）")]
    ChecksumMismatch { file: String },
}

/// 配布物の取得手段。テストでは偽物に差し替えて、ネットワークなしで更新方針を検証する。
pub trait Remote {
    /// 小さなテキスト（チェックサム）を取得する
    fn text(&self, url: &str) -> impl Future<Output = Result<String, InstallError>>;
    /// 配布物を `dest` へダウンロードする。受信の都度 `on_progress(受信済み, 総量)` を呼ぶ
    fn download(
        &self,
        url: &str,
        dest: &Path,
        on_progress: impl FnMut(u64, Option<u64>),
    ) -> impl Future<Output = Result<(), InstallError>>;
}

/// 取得・更新の進行状況。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallEvent {
    Checking,
    /// これから取得する配布物（取得順）。全体の進捗を表示するため、ダウンロードの前にまとめて通知する
    Planned(Vec<Package>),
    Downloading(Package),
    /// ダウンロードの進捗（バイト数）。総量が分からなければ `None`
    Progress {
        package: Package,
        downloaded: u64,
        total: Option<u64>,
    },
}

/// 取得・更新の結果。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnsureReport {
    /// 取得し直した配布物
    pub installed: Vec<Package>,
    /// 更新を確認・取得できなかった理由。配置済みの版で続行した場合に設定される
    pub check_failed: Option<String>,
}

/// 外部バイナリを取得・更新し、配置済みの状態にする。
pub async fn ensure_tools<R: Remote>(
    remote: &R,
    tools: &Toolset,
    assets: &ReleaseAssets,
    on_event: &mut impl FnMut(InstallEvent),
) -> Result<EnsureReport, InstallError> {
    on_event(InstallEvent::Checking);
    let missing = tools.missing();
    let is_missing = |package: Package| tools_of(package).iter().any(|tool| missing.contains(tool));
    let mut manifest = Manifest::load(tools.dir());
    let mut report = EnsureReport::default();

    // まず取得する配布物をすべて決める（全体の進捗を表示するため、ダウンロードの前に決めて通知する）
    let mut planned: Vec<(Package, String)> = Vec::new();
    let ytdlp_present = !is_missing(Package::YtDlp);
    let mut ytdlp_changed = false;
    if let Some(hash) = tolerate(
        fetch_expected_hash(remote, assets.get(Package::YtDlp)).await,
        ytdlp_present,
        &mut report,
    )? {
        // yt-dlp は実行ファイル単体で配布されるため、記録ではなく配置済みのファイル自体と比べる
        ytdlp_changed = sha256_file(&tools.path(Tool::YtDlp)).ok().as_ref() != Some(&hash);
        if ytdlp_changed {
            planned.push((Package::YtDlp, hash));
        }
    }
    for package in [Package::Ffmpeg, Package::Deno] {
        let present = !is_missing(package);
        if !(ytdlp_changed || !present) {
            continue;
        }
        let Some(hash) = tolerate(
            fetch_expected_hash(remote, assets.get(package)).await,
            present,
            &mut report,
        )?
        else {
            continue;
        };
        if present && manifest.hash_of(package) == Some(hash.as_str()) {
            continue;
        }
        planned.push((package, hash));
    }
    if planned.is_empty() {
        return Ok(report);
    }

    on_event(InstallEvent::Planned(
        planned.iter().map(|(p, _)| *p).collect(),
    ));
    for (package, hash) in planned {
        on_event(InstallEvent::Downloading(package));
        let result = install(
            remote,
            tools,
            package,
            assets.get(package),
            &hash,
            |downloaded, total| {
                on_event(InstallEvent::Progress {
                    package,
                    downloaded,
                    total,
                });
            },
        )
        .await;
        if tolerate(result, !is_missing(package), &mut report)?.is_some() {
            if package != Package::YtDlp {
                manifest.set(package, hash);
                manifest.save(tools.dir())?;
            }
            report.installed.push(package);
        }
    }
    Ok(report)
}

/// 通信の失敗（確認・取得できない）は、配置済みの版があれば警告として記録して続行する。
///
/// チェックサムの不一致は改ざん・破損の恐れがあるため、配置済みの版があっても止める
fn tolerate<T>(
    result: Result<T, InstallError>,
    present: bool,
    report: &mut EnsureReport,
) -> Result<Option<T>, InstallError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e @ (InstallError::Http(_) | InstallError::ChecksumNotFound { .. })) if present => {
            report.check_failed = Some(e.to_string());
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// 配布物に含まれる実行ファイル
fn tools_of(package: Package) -> &'static [Tool] {
    match package {
        Package::YtDlp => &[Tool::YtDlp],
        Package::Ffmpeg => &[Tool::Ffmpeg, Tool::Ffprobe],
        Package::Deno => &[Tool::Deno],
    }
}

async fn fetch_expected_hash<R: Remote>(remote: &R, asset: &Asset) -> Result<String, InstallError> {
    let sums = remote.text(&asset.sums_url).await?;
    expected_sha256(&sums, &asset.file_name).ok_or_else(|| InstallError::ChecksumNotFound {
        url: asset.sums_url.clone(),
        file: asset.file_name.clone(),
    })
}

/// 配布物を取得・検証し、含まれる実行ファイルを配置先へ置き換える。
///
/// 配置先と同じディレクトリの一時領域で検証・展開を終えてから差し替えるため、
/// 途中で失敗しても配置済みのファイルは壊れない
async fn install<R: Remote>(
    remote: &R,
    tools: &Toolset,
    package: Package,
    asset: &Asset,
    expected_hash: &str,
    on_progress: impl FnMut(u64, Option<u64>),
) -> Result<(), InstallError> {
    std::fs::create_dir_all(tools.dir())?;
    let work = tempfile::tempdir_in(tools.dir())?;
    let downloaded = work.path().join(&asset.file_name);
    remote
        .download(&asset.url, &downloaded, on_progress)
        .await?;
    if sha256_file(&downloaded)? != expected_hash {
        return Err(InstallError::ChecksumMismatch {
            file: asset.file_name.clone(),
        });
    }

    let names: Vec<String> = tools_of(package).iter().map(|t| t.file_name()).collect();
    if asset.kind == AssetKind::Executable {
        std::fs::rename(&downloaded, work.path().join(&names[0]))?;
        set_executable(&work.path().join(&names[0]))?;
    } else {
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        extract_files(&downloaded, asset.kind, &names, work.path())?;
    }
    for tool in tools_of(package) {
        std::fs::rename(work.path().join(tool.file_name()), tools.path(*tool))?;
    }
    Ok(())
}

#[cfg(unix)]
fn set_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    // sha2 0.11 の出力型は `{:x}` で整形できないため、同じ RustCrypto の base16ct で16進にする
    Ok(base16ct::lower::encode_string(&hasher.finalize()))
}

/// 配置済みのアーカイブ配布物（ffmpeg / deno）の版の記録。
///
/// 展開後の実行ファイルからは配布物のチェックサムを再計算できないため、
/// 取得時の配布物のチェックサムを配置先の `versions.json` に残す
#[derive(Debug, Default)]
struct Manifest {
    hashes: BTreeMap<String, String>,
}

const MANIFEST_FILE: &str = "versions.json";

impl Manifest {
    /// 記録が無い・読めない場合は空とみなす（次回の更新時に取得し直される）
    fn load(dir: &Path) -> Self {
        let hashes = std::fs::read_to_string(dir.join(MANIFEST_FILE))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self { hashes }
    }

    fn save(&self, dir: &Path) -> std::io::Result<()> {
        let text =
            serde_json::to_string_pretty(&self.hashes).expect("文字列の対応表は常に直列化できる");
        std::fs::write(dir.join(MANIFEST_FILE), text)
    }

    fn hash_of(&self, package: Package) -> Option<&str> {
        self.hashes.get(&package_key(package)).map(String::as_str)
    }

    fn set(&mut self, package: Package, hash: String) {
        self.hashes.insert(package_key(package), hash);
    }
}

fn package_key(package: Package) -> String {
    package.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binary::{Tool, Toolset};
    use crate::install::test_support::{make_tar_xz, make_zip};
    use crate::install::{Asset, AssetKind, Package, ReleaseAssets};
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::Mutex;

    /// 配布元を模した偽の取得手段。公開中の配布物とチェックサムをメモリに持つ
    #[derive(Default)]
    struct FakeRemote {
        files: HashMap<String, Vec<u8>>,
        downloaded: Mutex<Vec<String>>,
    }

    impl FakeRemote {
        /// 配布物とそのチェックサムを公開する
        fn publish(&mut self, asset: &Asset, content: Vec<u8>) {
            let hash = base16ct::lower::encode_string(&Sha256::digest(&content));
            let sums = format!("{hash}  {}\n", asset.file_name);
            self.files.insert(asset.sums_url.clone(), sums.into_bytes());
            self.files.insert(asset.url.clone(), content);
        }

        fn downloaded(&self) -> Vec<String> {
            self.downloaded.lock().unwrap().clone()
        }
    }

    impl Remote for FakeRemote {
        async fn text(&self, url: &str) -> Result<String, InstallError> {
            let bytes = self
                .files
                .get(url)
                .ok_or_else(|| InstallError::Http(format!("404: {url}")))?;
            Ok(String::from_utf8(bytes.clone()).unwrap())
        }

        async fn download(
            &self,
            url: &str,
            dest: &Path,
            mut on_progress: impl FnMut(u64, Option<u64>),
        ) -> Result<(), InstallError> {
            let bytes = self
                .files
                .get(url)
                .ok_or_else(|| InstallError::Http(format!("404: {url}")))?;
            self.downloaded.lock().unwrap().push(url.to_string());
            std::fs::write(dest, bytes)?;
            let size = bytes.len() as u64;
            on_progress(size, Some(size));
            Ok(())
        }
    }

    fn assets() -> ReleaseAssets {
        ReleaseAssets::current().expect("テストは対応プラットフォームで実行する")
    }

    /// 配布物と同じ形式（実行ファイル単体 / zip / tar.xz）で、中身に版を書いた配布物を作る
    fn package_content(asset: &Asset, tools: &[Tool], version: &str) -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(&asset.file_name);
        let entries: Vec<(String, Vec<u8>)> = tools
            .iter()
            .map(|t| {
                (
                    format!("dist/bin/{}", t.file_name()),
                    format!("{t} {version}").into_bytes(),
                )
            })
            .collect();
        let entries: Vec<(&str, &[u8])> = entries
            .iter()
            .map(|(n, d)| (n.as_str(), d.as_slice()))
            .collect();
        match asset.kind {
            AssetKind::Executable => return entries[0].1.to_vec(),
            AssetKind::Zip => make_zip(&path, &entries),
            AssetKind::TarXz => make_tar_xz(&path, &entries),
        }
        std::fs::read(path).unwrap()
    }

    /// 3つの配布物を、それぞれ指定の版で公開する
    fn publish_all(remote: &mut FakeRemote, ytdlp: &str, ffmpeg: &str, deno: &str) {
        let assets = assets();
        for (package, tools, version) in [
            (Package::YtDlp, vec![Tool::YtDlp], ytdlp),
            (Package::Ffmpeg, vec![Tool::Ffmpeg, Tool::Ffprobe], ffmpeg),
            (Package::Deno, vec![Tool::Deno], deno),
        ] {
            let asset = assets.get(package);
            let content = package_content(asset, &tools, version);
            remote.publish(asset, content);
        }
    }

    fn installed_version(tools: &Toolset, tool: Tool) -> String {
        String::from_utf8(std::fs::read(tools.path(tool)).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn 外部バイナリが一つも無ければすべて取得する() {
        let dir = tempfile::tempdir().unwrap();
        let tools = Toolset::new(dir.path());
        let mut remote = FakeRemote::default();
        publish_all(&mut remote, "v1", "v1", "v1");

        let report = ensure_tools(&remote, &tools, &assets(), &mut |_| {})
            .await
            .unwrap();

        assert_eq!(tools.missing(), vec![]);
        assert_eq!(installed_version(&tools, Tool::YtDlp), "yt-dlp v1");
        assert_eq!(installed_version(&tools, Tool::Ffmpeg), "ffmpeg v1");
        assert_eq!(installed_version(&tools, Tool::Ffprobe), "ffprobe v1");
        assert_eq!(installed_version(&tools, Tool::Deno), "deno v1");
        assert_eq!(
            report.installed,
            vec![Package::YtDlp, Package::Ffmpeg, Package::Deno]
        );
        assert_eq!(remote.downloaded().len(), 3);
    }

    /// v1 一式を配置済みの状態を作る
    async fn installed_v1() -> (tempfile::TempDir, Toolset, FakeRemote) {
        let dir = tempfile::tempdir().unwrap();
        let tools = Toolset::new(dir.path());
        let mut remote = FakeRemote::default();
        publish_all(&mut remote, "v1", "v1", "v1");
        ensure_tools(&remote, &tools, &assets(), &mut |_| {})
            .await
            .unwrap();
        (dir, tools, remote)
    }

    async fn ensure(remote: &FakeRemote, tools: &Toolset) -> EnsureReport {
        ensure_tools(remote, tools, &assets(), &mut |_| {})
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn yt_dlpに変化が無ければ何も取得しない() {
        let (_dir, tools, remote) = installed_v1().await;

        let report = ensure(&remote, &tools).await;

        assert_eq!(report.installed, vec![]);
        assert_eq!(remote.downloaded().len(), 3, "初回の取得分のみ");
    }

    #[tokio::test]
    async fn yt_dlpに変化が無ければffmpegやdenoの新版があっても取得しない() {
        // ffmpeg（約 200MB）は YouTube の仕様変更と無関係に毎日更新されるため、毎回は追従しない
        let (_dir, tools, mut remote) = installed_v1().await;
        publish_all(&mut remote, "v1", "v2", "v2");

        let report = ensure(&remote, &tools).await;

        assert_eq!(report.installed, vec![]);
        assert_eq!(installed_version(&tools, Tool::Ffmpeg), "ffmpeg v1");
    }

    #[tokio::test]
    async fn yt_dlpが変われば取得し直し_変化のあったものだけ取得し直す() {
        let (_dir, tools, mut remote) = installed_v1().await;
        publish_all(&mut remote, "v2", "v2", "v1");

        let report = ensure(&remote, &tools).await;

        assert_eq!(report.installed, vec![Package::YtDlp, Package::Ffmpeg]);
        assert_eq!(installed_version(&tools, Tool::YtDlp), "yt-dlp v2");
        assert_eq!(installed_version(&tools, Tool::Ffmpeg), "ffmpeg v2");
        assert_eq!(installed_version(&tools, Tool::Ffprobe), "ffprobe v2");
        assert_eq!(installed_version(&tools, Tool::Deno), "deno v1");
    }

    #[tokio::test]
    async fn yt_dlpに変化が無くても欠けているツールは取得する() {
        let (_dir, tools, remote) = installed_v1().await;
        std::fs::remove_file(tools.path(Tool::Ffprobe)).unwrap();

        let report = ensure(&remote, &tools).await;

        assert_eq!(report.installed, vec![Package::Ffmpeg]);
        assert_eq!(tools.missing(), vec![]);
    }

    #[tokio::test]
    async fn 配布物のチェックサムが一致しなければ配置済みのファイルを置き換えずエラーにする() {
        let (_dir, tools, mut remote) = installed_v1().await;
        publish_all(&mut remote, "v2", "v1", "v1");
        // 配布物だけが差し替えられた（改ざん・破損）状態
        let ytdlp = assets().get(Package::YtDlp).url.clone();
        remote.files.insert(ytdlp, b"tampered".to_vec());

        let result = ensure_tools(&remote, &tools, &assets(), &mut |_| {}).await;

        assert!(matches!(result, Err(InstallError::ChecksumMismatch { .. })));
        assert_eq!(installed_version(&tools, Tool::YtDlp), "yt-dlp v1");
    }

    #[tokio::test]
    async fn 更新を確認できなくても外部バイナリが揃っていれば警告付きで続行する() {
        let (_dir, tools, mut remote) = installed_v1().await;
        remote.files.clear(); // オフライン相当

        let report = ensure(&remote, &tools).await;

        assert_eq!(report.installed, vec![]);
        assert!(report.check_failed.is_some());
    }

    #[tokio::test]
    async fn 新版のダウンロードに失敗しても配置済みの版があれば警告付きで続行する() {
        let (_dir, tools, mut remote) = installed_v1().await;
        publish_all(&mut remote, "v2", "v1", "v1");
        // チェックサムは取得できたが、配布物の取得が途中で失敗した状態
        let ytdlp = assets().get(Package::YtDlp).url.clone();
        remote.files.remove(&ytdlp);

        let report = ensure(&remote, &tools).await;

        assert!(report.check_failed.is_some());
        assert_eq!(installed_version(&tools, Tool::YtDlp), "yt-dlp v1");
    }

    #[tokio::test]
    async fn yt_dlpが揃っていても他のツールが欠けたまま取得できなければエラーにする() {
        let (_dir, tools, mut remote) = installed_v1().await;
        std::fs::remove_file(tools.path(Tool::Ffmpeg)).unwrap();
        remote.files.clear(); // オフライン相当

        let result = ensure_tools(&remote, &tools, &assets(), &mut |_| {}).await;

        assert!(result.is_err());
    }

    #[tokio::test]
    async fn 更新を確認できず外部バイナリが欠けていればエラーにする() {
        let dir = tempfile::tempdir().unwrap();
        let tools = Toolset::new(dir.path());
        let remote = FakeRemote::default(); // オフライン相当

        let result = ensure_tools(&remote, &tools, &assets(), &mut |_| {}).await;

        assert!(matches!(result, Err(InstallError::Http(_))));
    }

    fn collect_events(remote: &FakeRemote, tools: &Toolset) -> Vec<InstallEvent> {
        let mut events = Vec::new();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime
            .block_on(ensure_tools(remote, tools, &assets(), &mut |e| {
                events.push(e)
            }))
            .unwrap();
        events
    }

    #[test]
    fn 取得する配布物をダウンロードの前にまとめて通知する() {
        // 準備中画面で、複数の配布物にまたがる全体の進捗を1本で表示するため
        let dir = tempfile::tempdir().unwrap();
        let tools = Toolset::new(dir.path());
        let mut remote = FakeRemote::default();
        publish_all(&mut remote, "v1", "v1", "v1");

        let events = collect_events(&remote, &tools);

        let planned = events
            .iter()
            .position(|e| {
                *e == InstallEvent::Planned(vec![Package::YtDlp, Package::Ffmpeg, Package::Deno])
            })
            .expect("取得予定が通知されていない");
        let first_download = events
            .iter()
            .position(|e| matches!(e, InstallEvent::Downloading(_)))
            .unwrap();
        assert!(planned < first_download, "{events:?}");
    }

    #[test]
    fn ダウンロード中は受信済みと総バイト数を通知する() {
        let dir = tempfile::tempdir().unwrap();
        let tools = Toolset::new(dir.path());
        let mut remote = FakeRemote::default();
        publish_all(&mut remote, "v1", "v1", "v1");
        let ytdlp_size = remote.files[&assets().get(Package::YtDlp).url].len() as u64;

        let events = collect_events(&remote, &tools);

        assert!(
            events.contains(&InstallEvent::Progress {
                package: Package::YtDlp,
                downloaded: ytdlp_size,
                total: Some(ytdlp_size),
            }),
            "{events:?}"
        );
    }
}
