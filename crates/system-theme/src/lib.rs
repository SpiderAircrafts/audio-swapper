//! システムのライト・ダーク（Windows の「アプリのモード」）の読み取りと、変化の待ち受け。
//!
//! winit（Slint）もテーマの変化を知らせるが、非公開の関数で読んでいるため、変化の知らせを
//! 受けた直後に古い値を読んで取りこぼし、遅れて切り替わることがある。ここではレジストリの値を
//! 直接読み、値が変わったときに Windows から知らせてもらう（RegNotifyChangeKeyValue）。

/// 配色
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Light,
    Dark,
}

/// 「アプリのモード」の値（AppsUseLightTheme）から配色を決める。値が無ければライト（Windows の既定）
pub fn scheme_from_value(apps_use_light_theme: Option<u32>) -> Scheme {
    match apps_use_light_theme {
        Some(0) => Scheme::Dark,
        _ => Scheme::Light,
    }
}

/// 今の配色。Windows 以外はダーク（アプリの元の配色）
pub fn current() -> Scheme {
    #[cfg(windows)]
    {
        windows_impl::current()
    }
    #[cfg(not(windows))]
    {
        Scheme::Dark
    }
}

/// 配色が変わるたびに `on_change` を呼ぶ（専用のスレッドで待ち受け、そのスレッドから呼ぶ）。
/// Windows 以外では何もしない
pub fn watch(on_change: impl Fn(Scheme) + Send + 'static) {
    #[cfg(windows)]
    windows_impl::watch(on_change);
    #[cfg(not(windows))]
    let _ = on_change;
}

#[cfg(windows)]
mod windows_impl {
    use super::{Scheme, scheme_from_value};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, KEY_QUERY_VALUE, REG_NOTIFY_CHANGE_LAST_SET,
        RRF_RT_REG_DWORD, RegCloseKey, RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW,
    };
    use windows::core::w;

    const KEY: windows::core::PCWSTR =
        w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    const VALUE: windows::core::PCWSTR = w!("AppsUseLightTheme");

    fn read(key: HKEY) -> Scheme {
        let mut data = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: data と size は呼び出しの間生きている
        let status = unsafe {
            RegGetValueW(
                key,
                None,
                VALUE,
                RRF_RT_REG_DWORD,
                None,
                Some((&mut data as *mut u32).cast()),
                Some(&mut size),
            )
        };
        scheme_from_value((status == ERROR_SUCCESS).then_some(data))
    }

    fn open(access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> Option<HKEY> {
        let mut key = HKEY::default();
        // SAFETY: 開いたキーは呼び出し側で閉じる
        let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, KEY, None, access, &mut key) };
        (status == ERROR_SUCCESS).then_some(key)
    }

    pub fn current() -> Scheme {
        match open(KEY_QUERY_VALUE) {
            Some(key) => {
                let scheme = read(key);
                // SAFETY: open で開いたキー
                let _ = unsafe { RegCloseKey(key) };
                scheme
            }
            None => scheme_from_value(None),
        }
    }

    pub fn watch(on_change: impl Fn(Scheme) + Send + 'static) {
        std::thread::spawn(move || {
            let Some(key) = open(KEY_QUERY_VALUE | KEY_NOTIFY) else {
                return;
            };
            let mut last = read(key);
            loop {
                // 値が書き換わるまで待つ（同期。1回の知らせごとに登録し直す）
                // SAFETY: key はこのスレッドが持ち続ける
                let status = unsafe {
                    RegNotifyChangeKeyValue(key, false, REG_NOTIFY_CHANGE_LAST_SET, None, false)
                };
                if status != ERROR_SUCCESS {
                    break;
                }
                let scheme = read(key);
                if scheme != last {
                    last = scheme;
                    on_change(scheme);
                }
            }
            // SAFETY: open で開いたキー
            let _ = unsafe { RegCloseKey(key) };
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn アプリのモードが0ならダーク_1ならライト() {
        assert_eq!(scheme_from_value(Some(0)), Scheme::Dark);
        assert_eq!(scheme_from_value(Some(1)), Scheme::Light);
    }

    #[test]
    fn 値が無ければライト() {
        // Windows の既定はライトで、一度もダークにしていなければ値が無いことがある
        assert_eq!(scheme_from_value(None), Scheme::Light);
    }

    #[cfg(windows)]
    #[test]
    fn 今の配色はレジストリの値と一致する() {
        let value = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "/v",
                "AppsUseLightTheme",
            ])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&value.stdout);
        let expected = if text.contains("0x0") {
            Scheme::Dark
        } else {
            Scheme::Light
        };

        assert_eq!(current(), expected);
    }
}
