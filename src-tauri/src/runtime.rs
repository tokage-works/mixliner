//! 実行環境に関する情報。保存先は環境変数から求める。
//!
//! 画面のファイル、テンプレート、アイコンの場所はここでは扱わない
//! （Tauri ではリソースを exe に埋め込むため、別の場所で扱う）。

use std::path::{Component, Path, PathBuf};

pub const APP_FOLDER: &str = "mixliner";
pub const WINDOW_TITLE: &str = "Mixliner";

/// 配布用のビルド（exe）か。
pub fn is_release() -> bool {
    !cfg!(debug_assertions)
}

/// 開発用の環境変数。配布用のビルドでは無視する。`MIXLINER_DEV_*` を読むのはここだけ。
fn dev_env(name: &str) -> Option<String> {
    if is_release() {
        None
    } else {
        std::env::var(name).ok()
    }
}

/// 開発時に読む DB（架空の DB）。鍵は通常どおり解決する。
pub fn dev_db_path() -> Option<String> {
    dev_env("MIXLINER_DEV_DB_PATH")
}

/// 開発用の DB が暗号化されていないか（1 なら平文として開く）。
pub fn dev_plain_db() -> bool {
    dev_env("MIXLINER_DEV_PLAIN_DB").as_deref() == Some("1")
}

/// Serato の履歴の DB。ファイルが無いこともある。
///
/// 開発用の DB を読むときは、本物の Serato の履歴は出さず、`MIXLINER_DEV_SERATO_DB` で指定したものだけを読む。
pub fn serato_db_path() -> Option<PathBuf> {
    let given = dev_env("MIXLINER_DEV_SERATO_DB").filter(|value| !value.is_empty());
    match given {
        Some(path) => Some(PathBuf::from(path)),
        None if dev_db_path().is_some() => None,
        None => Some(
            local_app_data_dir()
                .join("Serato")
                .join("Library")
                .join("master.sqlite"),
        ),
    }
}

/// 開発用の履歴では PC 上の本物のデータベースを探さない。
pub fn virtualdj_home() -> Option<(PathBuf, bool)> {
    if let Some(path) = dev_env("MIXLINER_DEV_VIRTUALDJ").filter(|s| !s.is_empty()) {
        return Some((PathBuf::from(path), false));
    }
    dev_db_path().is_none().then(|| {
        (
            crate::shell::virtualdj_home()
                .unwrap_or_else(|| local_app_data_dir().join("VirtualDJ")),
            true,
        )
    })
}

/// ドキュメントは OneDrive 等に移動できるので、ユーザーフォルダから組み立てない。
pub fn traktor_root() -> Option<PathBuf> {
    if let Some(root) = dev_env("MIXLINER_DEV_TRAKTOR").filter(|s| !s.is_empty()) {
        return Some(root.into());
    }
    if dev_db_path().is_some() {
        return None;
    }
    crate::shell::documents().map(|p| p.join("Native Instruments"))
}

/// 開発時のコピー先のフォルダ。指定すると、クリップボードの代わりに
/// `clipboard.txt`／`clipboard.png` へ書く（使い勝手のテストで、人のクリップボードを上書きしないため）。
/// エクスプローラーでファイルを見せる代わりに、そのパスを `revealed.txt` へ書く（人の画面に出さないため）。
/// SNS の投稿画面を開く代わりに、確認用の URL を `share-url.txt` へ書く。
pub fn dev_clipboard_dir() -> Option<PathBuf> {
    dev_env("MIXLINER_DEV_CLIPBOARD")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// 環境変数の値。未設定と空は None。
fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// ホームフォルダ。分からなければ現在のフォルダ。
fn home_dir() -> PathBuf {
    env_path("USERPROFILE")
        .or_else(|| env_path("HOME"))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// %APPDATA%。未設定なら既定の場所。
pub fn app_data_dir() -> PathBuf {
    env_path("APPDATA").unwrap_or_else(|| home_dir().join("AppData").join("Roaming"))
}

/// %LOCALAPPDATA%。未設定なら既定の場所。
pub fn local_app_data_dir() -> PathBuf {
    env_path("LOCALAPPDATA").unwrap_or_else(|| home_dir().join("AppData").join("Local"))
}

/// 設定、暗号化した鍵、テンプレート、ログの保存先。
pub fn user_data_dir() -> PathBuf {
    match dev_env("MIXLINER_DEV_USER_DATA").filter(|value| !value.is_empty()) {
        Some(over) => PathBuf::from(over),
        None => app_data_dir().join(APP_FOLDER),
    }
}

/// 通常はローミングしない場所。デモやテストの保存先は本物と分ける。
pub(crate) fn history_cache_dir(user_data: &Path) -> PathBuf {
    if user_data == app_data_dir().join(APP_FOLDER) {
        local_app_data_dir().join(APP_FOLDER).join("cache")
    } else {
        user_data.join("cache")
    }
}

/// Python の `Path.resolve()`（strict でない）に当たる処理。
/// 存在する一番深い親を実体のパスにし、残りをそのまま付ける。
pub fn resolve_path(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut base = absolute.as_path();
    loop {
        if let Ok(real) = base.canonicalize() {
            let mut resolved = strip_verbatim(real);
            resolved.extend(rest.iter().rev());
            return resolved;
        }
        match (base.parent(), base.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                base = parent;
            }
            _ => return absolute,
        }
    }
}

/// Windows の長いパスの接頭辞（バックスラッシュ 2 つ、?、バックスラッシュ）
const VERBATIM_PREFIX: &str = "\u{5c}\u{5c}?\u{5c}";

/// Windows の長いパスの形（ドライブ文字つき）を、普通の形に戻す（比較をそろえるため）。
fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(VERBATIM_PREFIX) {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

/// 比較用に、各要素を小文字にした列にする（Windows のパスは大文字小文字を区別しない）。
fn component_keys(path: &Path) -> Vec<String> {
    path.components()
        .map(|c| match c {
            Component::Normal(name) => name.to_string_lossy().to_lowercase(),
            other => other.as_os_str().to_string_lossy().to_lowercase(),
        })
        .collect()
}

/// 2 つのパスが同じか、どちらかがもう一方の中にあるか。
pub(crate) fn paths_overlap(a: &Path, b: &Path) -> bool {
    let (a, b) = (component_keys(a), component_keys(b));
    a.starts_with(&b) || b.starts_with(&a)
}

/// WebView2 の保存先が user_data と重なっていないか調べる。
fn check_storage(root: &Path, data: &Path) -> Result<(), String> {
    if paths_overlap(&resolve_path(root), &resolve_path(data)) {
        return Err("WebView2 の保存先が user_data と重なっています".to_string());
    }
    Ok(())
}

/// WebView2 の保存先。
///
/// private_mode では終了時にこのフォルダごと削除されるので、user_data と重ねない。
pub fn webview_storage_dir() -> Result<PathBuf, String> {
    let root = match dev_env("MIXLINER_DEV_USER_DATA").filter(|value| !value.is_empty()) {
        Some(over) => PathBuf::from(format!("{over}-wv2")),
        None => local_app_data_dir().join(APP_FOLDER).join("wv2"),
    };
    check_storage(&root, &user_data_dir())?;
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_match_python() {
        assert_eq!(APP_FOLDER, "mixliner");
        assert_eq!(WINDOW_TITLE, "Mixliner");
    }

    #[test]
    fn dev_env_is_ignored_in_release_only() {
        // 試験は debug ビルドで走る。環境変数を書き換えると他の試験と競合するので、読むだけ
        assert_eq!(is_release(), !cfg!(debug_assertions));
        if is_release() {
            assert!(dev_db_path().is_none());
            assert!(!dev_plain_db());
        }
    }

    #[test]
    fn default_storage_dirs_are_separate() {
        let user = app_data_dir().join(APP_FOLDER);
        let wv2 = local_app_data_dir().join(APP_FOLDER).join("wv2");
        assert!(check_storage(&wv2, &user).is_ok() || app_data_dir() == local_app_data_dir());
        assert!(user.ends_with(APP_FOLDER));
    }

    #[test]
    fn overlapping_storage_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("ud");
        // 同じ場所、中、外側、大文字小文字の違い
        assert!(check_storage(&data, &data).is_err());
        assert!(check_storage(&data.join("wv2"), &data).is_err());
        assert!(check_storage(tmp.path(), &data).is_err());
        let upper = tmp.path().join("UD");
        assert!(check_storage(&upper, &data).is_err());
        // 兄弟のフォルダ（MIXLINER_DEV_USER_DATA に "-wv2" を付けた形）は重ならない
        let sibling = tmp.path().join("ud-wv2");
        assert!(check_storage(&sibling, &data).is_ok());
        // 存在しないフォルダでも、親を辿って判定できる
        assert!(check_storage(&data.join("a").join("b"), &data).is_err());
    }
}
