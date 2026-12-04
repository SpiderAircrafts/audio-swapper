//! audio-swapper のインストーラーとアンインストーラー。
//!
//! 画面は管理者権限なしで動かし、利用者が［インストール］［アンインストール］を押したときだけ、
//! 同じ実行ファイルを管理者権限で起動し直して（UAC の確認）、コピー・レジストリ・ショートカットを
//! 任せる（作業役）。

#[cfg(windows)]
pub mod elevate;
pub mod files;
pub mod layout;
#[cfg(windows)]
pub mod os;
pub mod payload;
pub mod request;
#[cfg(windows)]
pub mod worker;
