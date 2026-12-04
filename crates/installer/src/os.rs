//! Windows の機能（フォルダの場所・ショートカット・レジストリ・管理者権限での起動・
//! 起動中のアプリの検出・UAC の盾のアイコン）。

use std::io;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HGDIOBJ,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, IPersistFile,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, INFINITE, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_ProgramFiles,
    IShellLinkW, KF_FLAG_DEFAULT, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, SHGSI_ICON,
    SHGetKnownFolderPath, SHGetStockIconInfo, SHSTOCKICONINFO, SIID_SHIELD, ShellExecuteExW,
    ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO, SW_HIDE};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, PWSTR, w};
use winreg::RegKey;
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE};

use crate::layout::{RegValue, UNINSTALL_KEY};

/// よく使うフォルダの場所
#[derive(Debug, Clone, Copy)]
pub enum Folder {
    /// Program Files（64bit）
    ProgramFiles,
    /// すべての利用者のスタートメニュー（プログラム）
    CommonPrograms,
    /// この利用者のデスクトップ
    Desktop,
    /// この利用者のアプリのデータ（%LOCALAPPDATA%）
    LocalAppData,
}

pub fn folder(folder: Folder) -> io::Result<PathBuf> {
    let id: &GUID = match folder {
        Folder::ProgramFiles => &FOLDERID_ProgramFiles,
        Folder::CommonPrograms => &FOLDERID_CommonPrograms,
        Folder::Desktop => &FOLDERID_Desktop,
        Folder::LocalAppData => &FOLDERID_LocalAppData,
    };
    // SAFETY: 受け取った文字列は読んだ後に CoTaskMemFree で解放する
    unsafe {
        let path: PWSTR =
            SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(io::Error::other)?;
        let result = path
            .to_string()
            .map(PathBuf::from)
            .map_err(io::Error::other);
        CoTaskMemFree(Some(path.as_ptr().cast()));
        result
    }
}

/// `target` を開くショートカット `lnk` を作る（既にあれば置き換える）
pub fn create_shortcut(lnk: &Path, target: &Path) -> io::Result<()> {
    // SAFETY: COM の呼び出し。初期化済み（S_FALSE）でも続けてよい
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(io::Error::other)?;
        link.SetPath(&HSTRING::from(target.as_os_str()))
            .map_err(io::Error::other)?;
        if let Some(dir) = target.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))
                .map_err(io::Error::other)?;
        }
        link.SetIconLocation(&HSTRING::from(target.as_os_str()), 0)
            .map_err(io::Error::other)?;
        let file: IPersistFile = link.cast().map_err(io::Error::other)?;
        file.Save(&HSTRING::from(lnk.as_os_str()), true)
            .map_err(io::Error::other)
    }
}

/// ファイルを消す。無ければ何もしない
pub fn remove_if_exists(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// 「インストールされているアプリ」に登録する（管理者権限が要る）
pub fn write_uninstall_entry(values: &[(&str, RegValue)]) -> io::Result<()> {
    let (key, _) = RegKey::predef(HKEY_LOCAL_MACHINE).create_subkey(UNINSTALL_KEY)?;
    for (name, value) in values {
        match value {
            RegValue::Text(text) => key.set_value(name, text)?,
            RegValue::Number(number) => key.set_value(name, number)?,
        }
    }
    Ok(())
}

/// 「インストールされているアプリ」から消す（管理者権限が要る）。無ければ何もしない
pub fn remove_uninstall_entry() -> io::Result<()> {
    match RegKey::predef(HKEY_LOCAL_MACHINE).delete_subkey_all(UNINSTALL_KEY) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// インストール済みの版。インストールされていなければ `None`（管理者権限は要らない）
pub fn installed_version() -> Option<String> {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(UNINSTALL_KEY, KEY_READ)
        .ok()?
        .get_value("DisplayVersion")
        .ok()
}

/// 書き込みの権限があるか（作業役が管理者権限で動いているかの確認に使う）
pub fn can_write_machine_settings() -> bool {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags("SOFTWARE", KEY_WRITE)
        .is_ok()
}

/// 管理者権限での起動の結果
#[derive(Debug)]
pub enum Elevated {
    /// 終了した（終了コード）
    Exited(u32),
    /// 利用者が UAC の確認で許可しなかった
    Cancelled,
}

/// `exe` を管理者権限で起動し（UAC の確認を出す）、終わるまで待つ。画面を止めないよう、
/// 別のスレッドから呼ぶこと
pub fn run_elevated(exe: &Path, args: &str) -> io::Result<Elevated> {
    let file = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: info の文字列は呼び出しの間生きている。得たプロセスのハンドルは閉じる
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                return Ok(Elevated::Cancelled);
            }
            return Err(io::Error::other(e));
        }
        let process = info.hProcess;
        let waited = WaitForSingleObject(process, INFINITE);
        let mut code = 1u32;
        let got = GetExitCodeProcess(process, &mut code);
        let _ = CloseHandle(process);
        if waited != WAIT_OBJECT_0 {
            return Err(io::Error::other("作業役の終了を待てませんでした"));
        }
        got.map_err(io::Error::other)?;
        Ok(Elevated::Exited(code))
    }
}

/// `exe` が起動中か（パスで比べる。大文字・小文字は区別しない）
pub fn is_running(exe: &Path) -> bool {
    let target = exe.to_string_lossy().to_lowercase();
    // SAFETY: 得たハンドルはすべて閉じる
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = false;
        let mut ok = Process32FirstW(snapshot, &mut entry).is_ok();
        while ok && !found {
            found =
                process_path(entry.th32ProcessID).is_some_and(|path| path.to_lowercase() == target);
            ok = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
        found
    }
}

fn process_path(pid: u32) -> Option<String> {
    // SAFETY: 得たハンドルは閉じる
    unsafe {
        let process: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        result.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// UAC の盾のアイコン（Windows が使っているもの）。幅・高さと RGBA の画素。取れなければ `None`
pub fn shield_icon() -> Option<(u32, u32, Vec<u8>)> {
    // SAFETY: 得たアイコン・ビットマップ・DC はすべて解放する
    unsafe {
        let mut info = SHSTOCKICONINFO {
            cbSize: size_of::<SHSTOCKICONINFO>() as u32,
            ..Default::default()
        };
        SHGetStockIconInfo(SIID_SHIELD, SHGSI_ICON, &mut info).ok()?;
        let mut icon = ICONINFO::default();
        let got = GetIconInfo(info.hIcon, &mut icon);
        let _ = DestroyIcon(info.hIcon);
        got.ok()?;
        let pixels = bitmap_rgba(icon.hbmColor);
        let _ = DeleteObject(HGDIOBJ(icon.hbmColor.0));
        let _ = DeleteObject(HGDIOBJ(icon.hbmMask.0));
        pixels
    }
}

/// 32bit のビットマップを RGBA の画素にする
unsafe fn bitmap_rgba(
    bitmap: windows::Win32::Graphics::Gdi::HBITMAP,
) -> Option<(u32, u32, Vec<u8>)> {
    // SAFETY: 呼び出し側が有効なビットマップを渡す。DC は解放する
    unsafe {
        let mut header = BITMAP::default();
        let size = size_of::<BITMAP>() as i32;
        if GetObjectW(
            HGDIOBJ(bitmap.0),
            size,
            Some((&mut header as *mut BITMAP).cast()),
        ) == 0
        {
            return None;
        }
        let (width, height) = (header.bmWidth, header.bmHeight);
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // 負の高さで上から下の並びにする
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        let dc = CreateCompatibleDC(None);
        let lines = GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        if lines == 0 {
            return None;
        }
        // BGRA → RGBA
        for px in pixels.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        Some((width as u32, height as u32, pixels))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_filesは64bit版の場所() {
        let dir = folder(Folder::ProgramFiles).unwrap();

        assert!(dir.ends_with("Program Files"), "{dir:?}");
    }

    #[test]
    fn 盾のアイコンは色の付いた正方形の画像() {
        let (width, height, pixels) = shield_icon().unwrap();

        assert_eq!(width, height);
        assert_eq!(pixels.len(), (width * height * 4) as usize);
        // 透明でない画素がある（アルファ付きで取れている）
        assert!(pixels.as_chunks::<4>().0.iter().any(|px| px[3] == 255));
    }

    #[test]
    fn 自分自身は起動中と分かり_無いファイルは起動中でない() {
        let me = std::env::current_exe().unwrap();

        assert!(is_running(&me));
        assert!(!is_running(&me.with_file_name("存在しない.exe")));
    }

    #[test]
    fn ショートカットを作れる() {
        let root = tempfile::tempdir().unwrap();
        let lnk = root.path().join("テスト.lnk");

        create_shortcut(&lnk, &std::env::current_exe().unwrap()).unwrap();

        assert!(lnk.is_file());
    }
}
