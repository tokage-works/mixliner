//! 配布（Velopack）のインストールと更新。
//!
//! Velopack でインストールしたもの（Setup とポータブル版の zip）だけが更新を確かめる。
//! debug 版や、exe だけを取り出して置いたものは、`UpdateManager::new` が失敗するので何もしない。
//! ダウンロードしたまま終了した版は、次の起動で、単一起動の判定を通った（1 つ目の）プロセスだけが
//! `apply_pending_on_startup` で入れる。Velopack の起動時の自動適用は使わない（2 つ目の起動でも適用が始まり、
//! 適用が動いている 1 つ目のプロセスを止めてしまうため）。
//!
//! 失敗は画面に出さず、ログに種類の名前だけを残す（URL やエラーの本文は書かない）。

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

#[cfg(feature = "dev-feed")]
use velopack::sources::FileSource;
#[cfg(not(feature = "dev-feed"))]
use velopack::sources::GithubSource;
use velopack::{Error, UpdateCheck, UpdateInfo, UpdateManager, VelopackApp};

use crate::logs;
use crate::sync::lock;

/// 更新の取得元（GitHub のリポジトリの Releases）。Cargo.toml の repository の値
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// 最初の確認までの待ち。開発用の更新元は手元のフォルダを読むだけなので短くてよい
#[cfg(feature = "dev-feed")]
pub const FIRST_CHECK_DELAY: Duration = Duration::from_secs(20);
/// 確認の間隔（ダウンロードの後も、さらに新しい版が出ていないかを確かめ続ける）
#[cfg(feature = "dev-feed")]
pub const CHECK_INTERVAL: Duration = Duration::from_secs(10 * 60);
#[cfg(not(feature = "dev-feed"))]
pub const FIRST_CHECK_DELAY: Duration = Duration::from_secs(0);
#[cfg(not(feature = "dev-feed"))]
pub const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

/// 開発用の更新元の、Dropbox のフォルダの下の置き場。scripts/dist-dev.mjs の FEED_DIR_NAME と同じ値
#[cfg(feature = "dev-feed")]
const DEV_FEED_DIR: &str = ".rekordbox-setlist-recorder\\releases";

/// Velopack の起動時の処理。main の最初（単一起動やウィンドウより前）に呼ぶ。
/// インストールやアンインストールのときに Velopack から呼ばれたら、ここで終了する。
/// ダウンロード済みの版はここでは入れない（`apply_pending_on_startup` で入れる）。
/// 返すのは、Velopack が更新の後に起動し直したものか（入れ替えに失敗して、前の版を起動し直したときも true）。
pub fn handle_startup() -> bool {
    let mut restarted = false;
    VelopackApp::build()
        .set_auto_apply_on_startup(false)
        .on_restarted(|_| restarted = true)
        .run();
    restarted
}

/// 起動時に入れる、ダウンロード済みの版。試験では偽物を渡す。
pub trait PendingUpdate {
    /// ダウンロード済みで、今の版より新しい版があるか
    fn has_pending(&self) -> bool;
    /// 入れて起動し直すよう頼み、このプロセスを終える（成功したら戻らない）。戻ったら失敗の種類
    fn apply_and_restart(&self) -> &'static str;
}

/// ダウンロード済みの版があれば、入れて起動し直す。単一起動の判定を通った後、ウィンドウを作る前に呼ぶ。
/// 戻ったら（新しい版がない、適用を頼めなかった）、今の版で起動を続ける。
///
/// restarted は `handle_startup` の結果。入れ替えの失敗はここへ戻らず、Velopack が前の版を起動し直す。
/// その起動でもまだ新しい版が残っているのは、入れ替えに失敗したとき。続けて試すと、起動と失敗を
/// 繰り返して画面が出ないので、今の版で開く（画面のボタンか、次の起動でもう一度試せる）。
pub fn apply_pending_on_startup(update: &dyn PendingUpdate, restarted: bool) {
    if !update.has_pending() {
        return;
    }
    if restarted {
        logs::failure("update.apply_pending", Some("NotReplaced"));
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
    /// ダウンロードまで済んだ版（入れるのはこれ。found はその後に新しい版を見つけると変わる）
    downloaded: Mutex<Option<UpdateInfo>>,
    /// 最後にログへ書いた失敗（段階と種類）。同じ失敗を続けて書かないために覚え、成功したら忘れる
    last_failure: Mutex<Option<(&'static str, &'static str)>>,
}

/// 開発用の更新元。インストールしていない、Dropbox が見つからないときは None
#[cfg(feature = "dev-feed")]
fn manager() -> Option<UpdateManager> {
    let dir = dropbox_root()?.join(DEV_FEED_DIR);
    UpdateManager::new(FileSource::new(dir), None, None).ok()
}

/// 公開用の更新元（GitHub の Releases）。インストールしていないときは None
#[cfg(not(feature = "dev-feed"))]
fn manager() -> Option<UpdateManager> {
    UpdateManager::new(GithubSource::new(REPOSITORY, None, false), None, None).ok()
}

/// この PC の Dropbox のフォルダ。Dropbox アプリの info.json から読む
#[cfg(feature = "dev-feed")]
fn dropbox_root() -> Option<PathBuf> {
    ["LOCALAPPDATA", "APPDATA"].iter().find_map(|var| {
        let base = std::env::var_os(var)?;
        let info = std::path::Path::new(&base)
            .join("Dropbox")
            .join("info.json");
        let text = std::fs::read_to_string(info).ok()?;
        dropbox_path_in(&text).filter(|path| path.is_dir())
    })
}

/// info.json の `personal.path`、無ければ `business.path`（先頭に BOM が付いていることがある）
#[cfg_attr(not(feature = "dev-feed"), allow(dead_code))]
fn dropbox_path_in(text: &str) -> Option<PathBuf> {
    let value: serde_json::Value =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    ["personal", "business"].iter().find_map(|key| {
        let path = value.get(key)?.get("path")?.as_str()?;
        (!path.is_empty()).then(|| PathBuf::from(path))
    })
}

/// 同じ段階の同じ種類の失敗を続けて書かないための判定。書くべきなら true（覚え直す）
fn should_log_failure(
    last: &mut Option<(&'static str, &'static str)>,
    stage: &'static str,
    kind: &'static str,
) -> bool {
    if *last == Some((stage, kind)) {
        return false;
    }
    *last = Some((stage, kind));
    true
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
        let manager = manager();
        if manager.is_none() {
            logs::event("update.not_installed");
        }
        Self {
            manager,
            found: Mutex::new(None),
            downloaded: Mutex::new(None),
            last_failure: Mutex::new(None),
        }
    }

    /// 確認とダウンロードの失敗を、前回と同じ種類でなければログに書く
    fn report_failure(&self, stage: &'static str, err: &Error) {
        let kind = error_kind(err);
        if should_log_failure(&mut lock(&self.last_failure), stage, kind) {
            logs::failure(stage, Some(kind));
        }
    }

    fn forget_failure(&self) {
        *lock(&self.last_failure) = None;
    }

    /// 新しい版を探す。見つかったら版の文字列。インストールしていない、新しい版がない、失敗したときは None。
    /// 通信するので、UI スレッドの外で呼ぶ。
    pub fn find(&self) -> Option<String> {
        let manager = self.manager.as_ref()?;
        let info = match manager.check_for_updates() {
            Ok(UpdateCheck::UpdateAvailable(info)) => *info,
            Ok(UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty) => {
                self.forget_failure();
                logs::event("update.none");
                return None;
            }
            Err(err) => {
                self.report_failure("update.check", &err);
                return None;
            }
        };
        self.forget_failure();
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
                *lock(&self.downloaded) = Some(info);
                self.forget_failure();
                logs::event("update.downloaded");
                true
            }
            Err(err) => {
                self.report_failure("update.download", &err);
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
        let Some(info) = lock(&self.downloaded).clone() else {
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
        apply_pending_on_startup(&fake, false);
        assert_eq!(fake.applied.get(), 1);
    }

    #[test]
    fn failed_replacement_is_not_retried_right_after_restart() {
        // 入れ替えに失敗すると、Velopack は新しい版を残したまま、前の版を起動し直す
        let fake = FakePending {
            pending: true,
            applied: Cell::new(0),
        };
        apply_pending_on_startup(&fake, true);
        assert_eq!(fake.applied.get(), 0);
    }

    #[test]
    fn nothing_is_applied_without_pending_update() {
        let fake = FakePending {
            pending: false,
            applied: Cell::new(0),
        };
        apply_pending_on_startup(&fake, false);
        assert_eq!(fake.applied.get(), 0);
    }

    #[test]
    fn dropbox_path_is_read_from_info_json() {
        let with_bom = "\u{feff}{\"personal\": {\"path\": \"C:\\\\Users\\\\me\\\\Dropbox\"}}";
        assert_eq!(
            dropbox_path_in(with_bom),
            Some(PathBuf::from("C:\\Users\\me\\Dropbox"))
        );
        let business = r#"{"business": {"path": "D:\\Dropbox (Work)"}}"#;
        assert_eq!(
            dropbox_path_in(business),
            Some(PathBuf::from("D:\\Dropbox (Work)"))
        );
        let both = r#"{"business": {"path": "B"}, "personal": {"path": "P"}}"#;
        assert_eq!(dropbox_path_in(both), Some(PathBuf::from("P")));
        assert_eq!(dropbox_path_in(r#"{"personal": {"path": ""}}"#), None);
        assert_eq!(dropbox_path_in("{broken"), None);
    }

    #[test]
    fn same_failure_is_logged_only_once_in_a_row() {
        let mut last = None;
        assert!(should_log_failure(&mut last, "update.check", "Network"));
        assert!(!should_log_failure(&mut last, "update.check", "Network"));
        // 種類か段階が変われば書く
        assert!(should_log_failure(&mut last, "update.check", "Io"));
        assert!(should_log_failure(&mut last, "update.download", "Io"));
        // 成功して忘れたら、同じ失敗でもまた書く
        last = None;
        assert!(should_log_failure(&mut last, "update.download", "Io"));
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
