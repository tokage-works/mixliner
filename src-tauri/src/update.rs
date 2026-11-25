//! 配布（Velopack）のインストールと更新。
//!
//! Velopack でインストールしたもの（Setup とポータブル版の zip）だけが更新を確かめる。
//! debug 版や、exe だけを取り出して置いたものは、`UpdateManager::new` が失敗するので何もしない。
//! ダウンロードしたまま終了した版は、次の起動で、単一起動の判定を通った（1 つ目の）プロセスだけが
//! `apply_pending_on_startup` で入れる。Velopack の起動時の自動適用は使わない（2 つ目の起動でも適用が始まり、
//! 適用が動いている 1 つ目のプロセスを止めてしまうため）。
//!
//! 失敗は画面に出さず、ログに種類の名前だけを残す（URL やエラーの本文は書かない）。

use std::sync::Mutex;

use velopack::sources::GithubSource;
use velopack::{Error, UpdateCheck, UpdateInfo, UpdateManager, VelopackApp};

use crate::logs;
use crate::sync::lock;

/// 更新の取得元（GitHub のリポジトリの Releases）。Cargo.toml の repository の値
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// Velopack の起動時の処理。main の最初（単一起動やウィンドウより前）に呼ぶ。
/// インストールやアンインストールのときに Velopack から呼ばれたら、ここで終了する。
/// ダウンロード済みの版はここでは入れない（`apply_pending_on_startup` で入れる）。
pub fn handle_startup() {
    VelopackApp::build().set_auto_apply_on_startup(false).run();
}

/// 起動時に入れる、ダウンロード済みの版。試験では偽物を渡す。
pub trait PendingUpdate {
    /// ダウンロード済みで、今の版より新しい版があるか
    fn has_pending(&self) -> bool;
    /// 入れて起動し直すよう頼み、このプロセスを終える（成功したら戻らない）。戻ったら失敗の種類
    fn apply_and_restart(&self) -> &'static str;
}

/// ダウンロード済みの版があれば、入れて起動し直す。単一起動の判定を通った後、ウィンドウを作る前に呼ぶ。
/// 戻ったら（新しい版がない、適用に失敗した）、今の版で起動を続ける。
pub fn apply_pending_on_startup(update: &dyn PendingUpdate) {
    if !update.has_pending() {
        return;
    }
    logs::event("update.apply_pending");
    let kind = update.apply_and_restart();
    logs::failure("update.apply_pending", Some(kind));
}

/// 更新の確認、ダウンロード、適用。
pub struct Updater {
    /// Velopack でインストールしていなければ None
    manager: Option<UpdateManager>,
    /// 見つけた新しい版
    found: Mutex<Option<UpdateInfo>>,
}

impl Default for Updater {
    fn default() -> Self {
        Self::new()
    }
}

/// ログに書く失敗の種類。エラーの本文には URL やパスが入るので書かない。
fn error_kind(err: &Error) -> &'static str {
    match err {
        Error::FileNotFound(_) => "FileNotFound",
        Error::Io(_) => "Io",
        Error::ChecksumInvalid(..) => "ChecksumInvalid",
        Error::SizeInvalid(..) => "SizeInvalid",
        Error::Zip(_) => "Zip",
        Error::Network(_) => "Network",
        Error::Json(_) => "Json",
        Error::Semver(_) => "Semver",
        Error::InvalidPackage(_) => "InvalidPackage",
        Error::NotInstalled(_) => "NotInstalled",
        Error::NotSupported(_) => "NotSupported",
        Error::Other(_) => "Other",
        Error::Win32(_) => "Win32",
    }
}

impl Updater {
    pub fn new() -> Self {
        let source = GithubSource::new(REPOSITORY, None, false);
        let manager = UpdateManager::new(source, None, None).ok();
        if manager.is_none() {
            logs::event("update.not_installed");
        }
        Self {
            manager,
            found: Mutex::new(None),
        }
    }

    /// 新しい版を探す。見つかったら版の文字列。インストールしていない、新しい版がない、失敗したときは None。
    /// 通信するので、UI スレッドの外で呼ぶ。
    pub fn find(&self) -> Option<String> {
        let manager = self.manager.as_ref()?;
        let info = match manager.check_for_updates() {
            Ok(UpdateCheck::UpdateAvailable(info)) => *info,
            Ok(UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty) => {
                logs::event("update.none");
                return None;
            }
            Err(err) => {
                let kind = error_kind(&err);
                logs::failure("update.check", Some(kind));
                return None;
            }
        };
        let version = info.TargetFullRelease.Version.clone();
        *lock(&self.found) = Some(info);
        logs::event("update.found");
        Some(version)
    }

    /// find で見つけた版をダウンロードする。済んだら true。通信するので、UI スレッドの外で呼ぶ。
    pub fn download(&self) -> bool {
        let Some(manager) = self.manager.as_ref() else {
            return false;
        };
        let Some(info) = lock(&self.found).clone() else {
            return false;
        };
        match manager.download_updates(&info, None) {
            Ok(()) => {
                logs::event("update.downloaded");
                true
            }
            Err(err) => {
                let kind = error_kind(&err);
                logs::failure("update.download", Some(kind));
                false
            }
        }
    }

    /// ダウンロードした版を、このプロセスが終わった後に入れて起動し直すよう Velopack に頼む。
    /// 頼めたら true（呼んだ側でアプリを終える。Velopack は終了を 60 秒まで待つ）。
    pub fn apply_after_exit(&self) -> bool {
        let Some(manager) = self.manager.as_ref() else {
            return false;
        };
        let Some(info) = lock(&self.found).clone() else {
            return false;
        };
        match manager.wait_exit_then_apply_updates(&info, false, true, Vec::<String>::new()) {
            Ok(()) => {
                logs::event("update.apply");
                true
            }
            Err(err) => {
                let kind = error_kind(&err);
                logs::failure("update.apply", Some(kind));
                false
            }
        }
    }
}

impl PendingUpdate for Updater {
    fn has_pending(&self) -> bool {
        self.manager
            .as_ref()
            .is_some_and(|manager| manager.get_update_pending_restart().is_some())
    }

    fn apply_and_restart(&self) -> &'static str {
        let Some(manager) = self.manager.as_ref() else {
            return "NotInstalled";
        };
        let Some(asset) = manager.get_update_pending_restart() else {
            return "NoPending";
        };
        // 成功したら Velopack がこのプロセスを終える（このプロセスの終了を待って入れ替え、起動し直す）
        match manager.apply_updates_and_restart(&asset) {
            Ok(()) => "Returned",
            Err(err) => error_kind(&err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct FakePending {
        pending: bool,
        applied: Cell<u32>,
    }

    impl PendingUpdate for FakePending {
        fn has_pending(&self) -> bool {
            self.pending
        }
        fn apply_and_restart(&self) -> &'static str {
            // 失敗して戻った場合
            self.applied.set(self.applied.get() + 1);
            "Io"
        }
    }

    #[test]
    fn pending_update_is_applied_and_failure_continues_startup() {
        let fake = FakePending {
            pending: true,
            applied: Cell::new(0),
        };
        // 適用に失敗しても戻ってくる（呼んだ側は今の版で起動を続ける）
        apply_pending_on_startup(&fake);
        assert_eq!(fake.applied.get(), 1);
    }

    #[test]
    fn nothing_is_applied_without_pending_update() {
        let fake = FakePending {
            pending: false,
            applied: Cell::new(0),
        };
        apply_pending_on_startup(&fake);
        assert_eq!(fake.applied.get(), 0);
    }

    #[test]
    fn updater_outside_velopack_install_has_nothing_pending() {
        // 試験の exe は Velopack でインストールしていない
        let updater = Updater::new();
        assert!(!updater.has_pending());
        assert_eq!(updater.apply_and_restart(), "NotInstalled");
        assert_eq!(updater.find(), None);
        assert!(!updater.download());
        assert!(!updater.apply_after_exit());
    }
}
