//! 排他制御の小さな補助。

use std::sync::{Mutex, MutexGuard};

/// Mutex を取る。毒化していても（持っていたスレッドが panic しても）中身をそのまま使う。
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
