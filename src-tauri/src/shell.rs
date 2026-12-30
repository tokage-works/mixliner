//! ウィンドウの外側の仕事：単一起動、エラーのダイアログ、WebView2 の一時データの後始末、
//! OS のテーマに合うウィンドウの地の色。
//!
//! ウィンドウそのものの組み立ては host.rs にある。

use std::path::Path;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE,
    HWND,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, IsIconic, IsWindowVisible, MessageBoxW, SetForegroundWindow,
    ShowWindow, IDOK, MB_DEFBUTTON2, MB_ICONERROR, MB_ICONWARNING, MB_OKCANCEL, MB_SETFOREGROUND,
    SW_RESTORE,
};

use crate::runtime::{self, WINDOW_TITLE};
use crate::settings::ThemeChoice;

/// DJ ソフトが更新・差し替えを続けられるよう、共有はすべて許す。
pub(crate) fn open_history_file(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .open(path)
}

/// 履歴を読んだだけで、割り当て済みのネットワークドライブに接続しない。
pub(crate) fn local_drive(letter: char) -> bool {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE};
    let root = HSTRING::from(format!(r"{letter}:\"));
    matches!(
        unsafe { GetDriveTypeW(&root) },
        DRIVE_FIXED | DRIVE_REMOVABLE
    )
}

pub(crate) fn documents() -> Option<std::path::PathBuf> {
    use windows::Win32::UI::Shell::{
        FOLDERID_Documents, SHGetKnownFolderPath, KF_FLAG_DONT_VERIFY,
    };
    // Windows が返した文字列を所有する値に写し、元を解放する。フォルダの作成は頼まない。
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DONT_VERIFY, None).ok()?;
        let result = path.to_string().ok().map(std::path::PathBuf::from);
        windows::Win32::System::Com::CoTaskMemFree(Some(path.0.cast()));
        result
    }
}

pub(crate) fn virtualdj_home() -> Option<std::path::PathBuf> {
    use windows::Win32::System::Registry::RRF_RT_REG_SZ;
    let mut buf = vec![0u16; 32768];
    let mut size = (buf.len() * 2) as u32;
    // size はバイト数。REG_SZ の終端までを使う。
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(r"Software\VirtualDJ"),
            &HSTRING::from("HomeFolder"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if result != ERROR_SUCCESS {
        return None;
    }
    let end = buf.iter().position(|&v| v == 0)?;
    let path = std::path::PathBuf::from(String::from_utf16(&buf[..end]).ok()?);
    (path.is_absolute() && path.is_dir()).then_some(path)
}

/// 閉じたウィンドウのプロセスが後始末で残る時間の上限
pub const PREVIOUS_EXIT_TIMEOUT: Duration = Duration::from_secs(12);
/// WebView2 の一時データを消すのを待つ時間の上限
pub const STORAGE_REMOVE_TIMEOUT: Duration = Duration::from_secs(2);
const RETRY_INTERVAL: Duration = Duration::from_millis(200);

pub const WEBVIEW_ERROR: &str = "画面を表示できませんでした。\n\n\
Microsoft Edge WebView2 ランタイムが必要です。\
インストールされていない場合は Microsoft の配布ページから入手してください。";

/// ライトの地の色（ui/styles.css の :root の --bg。docs/DESIGN.md の bg）。
/// どちらかを変えたら、もう一方もそろえる（tests/ui.rs が一致を確かめる）
pub const BACKGROUND_LIGHT: (u8, u8, u8) = (0xE9, 0xEC, 0xF1);
/// ダークの地の色（ui/styles.css の data-theme="dark" の --bg）。そろえ方はライトと同じ
pub const BACKGROUND_DARK: (u8, u8, u8) = (0x10, 0x13, 0x18);

/// アプリのテーマの設定（HKCU の Personalize の AppsUseLightTheme）を読んだ結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeSetting {
    /// 値がある。0 ならダーク、ほかはライト
    Value(u32),
    /// キーか値が無い。Windows の既定のライトとみなす
    Missing,
    /// 読めなかった（型が違う、権限がない など）
    Unreadable,
}

/// テーマの設定に合う地の色。読めないときは、テーマを見る前と同じダークにする。
pub fn background_for(setting: ThemeSetting) -> (u8, u8, u8) {
    match setting {
        ThemeSetting::Value(0) | ThemeSetting::Unreadable => BACKGROUND_DARK,
        ThemeSetting::Value(_) | ThemeSetting::Missing => BACKGROUND_LIGHT,
    }
}

/// Windows のアプリのテーマの設定を読む。設定のテーマが「Windows の設定に合わせる」のときに使う。
pub fn read_theme_setting() -> ThemeSetting {
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            &HSTRING::from("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    if status == ERROR_SUCCESS {
        ThemeSetting::Value(value)
    } else if status == ERROR_FILE_NOT_FOUND {
        ThemeSetting::Missing
    } else {
        ThemeSetting::Unreadable
    }
}

/// 設定のテーマに合うウィンドウの地の色。ウィンドウを作るたびに求める。
pub fn window_background(theme: ThemeChoice) -> (u8, u8, u8) {
    match theme {
        ThemeChoice::Light => BACKGROUND_LIGHT,
        ThemeChoice::Dark => BACKGROUND_DARK,
        ThemeChoice::System => background_for(read_theme_setting()),
    }
}

/// エラーのダイアログを出す。
pub fn show_error(message: &str) {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(message),
            &HSTRING::from(WINDOW_TITLE),
            MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

/// 取り消せない操作の前に、OK か キャンセルかを尋ねる。既定のボタンは「キャンセル」。答えるまで戻らない
/// （UI スレッドから呼ばない）。owner は、その間操作できなくするウィンドウ。
pub fn confirm(owner: Option<HWND>, title: &str, message: &str) -> bool {
    // SAFETY: 文字列は呼び出しの間だけ生きる HSTRING。owner が無効なら失敗が返り、キャンセルとして扱う
    let answer = unsafe {
        MessageBoxW(
            owner,
            &HSTRING::from(message),
            &HSTRING::from(title),
            MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND,
        )
    };
    answer == IDOK
}

/// プロセスが終わるまで持ち続ける mutex。閉じない。
pub struct InstanceLock(#[allow(dead_code)] HANDLE);

// ハンドルは持っているだけで、どのスレッドからも使わない
unsafe impl Send for InstanceLock {}
unsafe impl Sync for InstanceLock {}

/// mutex の名前。user_data の場所ごとに分ける（Python 版と同じ名前になる）。
pub fn mutex_name(user_data: &Path) -> String {
    let resolved = runtime::resolve_path(user_data);
    let lowered = resolved.to_string_lossy().to_lowercase();
    let digest = Sha256::digest(lowered.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let separator = char::from(92);
    format!("Local{separator}mixliner-{}", &hex[..32])
}

/// 名前付き mutex を取る。既に別のプロセスが持っていれば None。
pub fn acquire_single_instance(user_data: &Path) -> Option<InstanceLock> {
    let name = HSTRING::from(mutex_name(user_data));
    unsafe {
        let handle = CreateMutexW(None, false, &name).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(InstanceLock(handle))
    }
}

/// エクスプローラーのウィンドウのクラス。「Mixliner」という名前のフォルダを開くと、タイトルが同じになる
const EXPLORER_CLASS: &str = "CabinetWClass";

/// タイトルがこのアプリと同じで、見えているウィンドウ（エクスプローラーを除く）
fn find_existing_window() -> Option<HWND> {
    let title = HSTRING::from(WINDOW_TITLE);
    let mut previous = None;
    unsafe {
        // 見つからなくなると Err になる
        while let Ok(hwnd) = FindWindowExW(None, previous, PCWSTR::null(), &title) {
            if hwnd.is_invalid() {
                return None;
            }
            let mut class = [0u16; 64];
            let length = GetClassNameW(hwnd, &mut class).max(0) as usize;
            if IsWindowVisible(hwnd).as_bool()
                && String::from_utf16_lossy(&class[..length]) != EXPLORER_CLASS
            {
                return Some(hwnd);
            }
            previous = Some(hwnd);
        }
    }
    None
}

/// 見えているウィンドウがあれば前面に出して true を返す。
pub fn focus_existing_window() -> bool {
    let Some(hwnd) = find_existing_window() else {
        return false;
    };
    unsafe {
        // 最小化しているときだけ戻す。SW_RESTORE は、最大化や、画面の端に並べた状態も解いてしまうため
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
        true
    }
}

/// mutex を取れたらそれを返す。既存のウィンドウを前面に出したら None を返す。
///
/// 閉じたウィンドウのプロセスは、後始末のためにしばらく残る。見えるウィンドウがない間は
/// 前のプロセスの終了を待って、続けて起動できるようにする。
pub fn wait_for_single_instance<L>(
    mut acquire: impl FnMut() -> Option<L>,
    mut focus: impl FnMut() -> bool,
    timeout: Duration,
    mut sleep: impl FnMut(Duration),
) -> Option<L> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(lock) = acquire() {
            return Some(lock);
        }
        if focus() || Instant::now() > deadline {
            return None;
        }
        sleep(RETRY_INTERVAL);
    }
}

/// 多重起動を防ぐ。2 つ目の起動なら既存のウィンドウを前面に出して None を返す（呼ぶ側で終了する）。
pub fn enter_single_instance(user_data: &Path) -> Option<InstanceLock> {
    wait_for_single_instance(
        || acquire_single_instance(user_data),
        focus_existing_window,
        PREVIOUS_EXIT_TIMEOUT,
        std::thread::sleep,
    )
}

/// WebView2 の一時データを消す。プロセスの終了を少し待つ。残れば次の起動で消す。
pub fn remove_storage(storage: &Path, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        let _ = std::fs::remove_dir_all(storage);
        if !storage.exists() || Instant::now() > deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn mutex_name_depends_on_user_data_but_not_on_case() {
        let dir = tempfile::tempdir().unwrap();
        let a = mutex_name(dir.path());
        let upper = dir.path().to_string_lossy().to_uppercase();
        assert_eq!(a, mutex_name(Path::new(&upper)));
        assert_ne!(a, mutex_name(&dir.path().join("other")));
        let prefix = format!("Local{}mixliner-", char::from(92));
        assert!(a.starts_with(&prefix));
        assert_eq!(a.len(), prefix.len() + 32);
    }

    #[test]
    fn second_acquire_fails_while_first_is_held() {
        let dir = tempfile::tempdir().unwrap();
        let first = acquire_single_instance(dir.path());
        assert!(first.is_some());
        assert!(acquire_single_instance(dir.path()).is_none());
    }

    #[test]
    fn wait_returns_lock_when_previous_process_exits() {
        let calls = Cell::new(0);
        let lock = wait_for_single_instance(
            || {
                calls.set(calls.get() + 1);
                (calls.get() >= 3).then_some(7)
            },
            || false,
            Duration::from_secs(5),
            |_| {},
        );
        assert_eq!(lock, Some(7));
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn wait_stops_when_existing_window_is_focused() {
        let lock: Option<u8> = wait_for_single_instance(
            || None,
            || true,
            Duration::from_secs(5),
            |_| panic!("前面に出したら待たない"),
        );
        assert_eq!(lock, None);
    }

    #[test]
    fn wait_gives_up_after_timeout() {
        let lock: Option<u8> =
            wait_for_single_instance(|| None, || false, Duration::ZERO, std::thread::sleep);
        assert_eq!(lock, None);
    }

    #[test]
    fn background_follows_apps_use_light_theme() {
        assert_eq!(background_for(ThemeSetting::Value(0)), BACKGROUND_DARK);
        assert_eq!(background_for(ThemeSetting::Value(1)), BACKGROUND_LIGHT);
        // 1 以外の 0 でない値もライト
        assert_eq!(background_for(ThemeSetting::Value(2)), BACKGROUND_LIGHT);
        // 値が無いのは Windows の既定（ライト）
        assert_eq!(background_for(ThemeSetting::Missing), BACKGROUND_LIGHT);
        // 読めないときはテーマを見る前と同じダーク
        assert_eq!(background_for(ThemeSetting::Unreadable), BACKGROUND_DARK);
    }

    #[test]
    fn reading_theme_setting_does_not_fail() {
        // 実行した PC の設定によって結果は変わる。落ちずに、どれかの色になることだけを見る
        let color = window_background(ThemeChoice::System);
        assert!(color == BACKGROUND_LIGHT || color == BACKGROUND_DARK);
    }

    #[test]
    fn chosen_theme_wins_over_windows() {
        assert_eq!(window_background(ThemeChoice::Light), BACKGROUND_LIGHT);
        assert_eq!(window_background(ThemeChoice::Dark), BACKGROUND_DARK);
    }

    #[test]
    fn remove_storage_deletes_folder() {
        let dir = tempfile::tempdir().unwrap();
        let storage = dir.path().join("wv2");
        std::fs::create_dir_all(storage.join("EBWebView")).unwrap();
        std::fs::write(storage.join("EBWebView").join("x"), b"1").unwrap();
        remove_storage(&storage, Duration::from_secs(1));
        assert!(!storage.exists());
        // 無くても失敗しない
        remove_storage(&storage, Duration::ZERO);
    }
}
