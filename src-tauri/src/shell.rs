//! ウィンドウの外側の仕事：単一起動、エラーのダイアログ、WebView2 の一時データの後始末。
//!
//! ウィンドウそのものの組み立ては main.rs にある。

use std::path::Path;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsWindowVisible, MessageBoxW, SetForegroundWindow, ShowWindow, MB_ICONERROR,
    MB_SETFOREGROUND, SW_RESTORE,
};

use crate::runtime::{self, WINDOW_TITLE};

/// 閉じたウィンドウのプロセスが後始末で残る時間の上限
pub const PREVIOUS_EXIT_TIMEOUT: Duration = Duration::from_secs(12);
/// WebView2 の一時データを消すのを待つ時間の上限
pub const STORAGE_REMOVE_TIMEOUT: Duration = Duration::from_secs(2);
const RETRY_INTERVAL: Duration = Duration::from_millis(200);

pub const WEBVIEW_ERROR: &str = "画面を表示できませんでした。\n\n\
Microsoft Edge WebView2 ランタイムが必要です。\
インストールされていない場合は Microsoft の配布ページから入手してください。";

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
    format!("Local{separator}rekordbox-setlist-recorder-{}", &hex[..32])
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

/// 見えているウィンドウがあれば前面に出して true を返す。
pub fn focus_existing_window() -> bool {
    unsafe {
        let Ok(hwnd) = FindWindowW(PCWSTR::null(), &HSTRING::from(WINDOW_TITLE)) else {
            return false;
        };
        if hwnd.is_invalid() || !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let _ = ShowWindow(hwnd, SW_RESTORE);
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
        let prefix = format!("Local{}rekordbox-setlist-recorder-", char::from(92));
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
