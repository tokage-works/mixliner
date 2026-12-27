//! 前の名前（rekordbox Setlist Recorder）で使っていた設定フォルダを、今の名前のフォルダに写す。
//!
//! 今の名前のフォルダがまだ無いときに 1 回だけ行う。前のフォルダは読むだけで、変えず、消さない。
//! 写し終えてから名前を変えるので、途中で止まっても、半端なフォルダを設定として読むことはない。

use std::fs;
use std::io;
use std::path::Path;

use crate::app::LIBRARY_DIR;
use crate::json_file::rename_with_retry;
use crate::runtime;
use crate::window_state::WINDOW_FILE;

/// 前の名前の設定フォルダ（%APPDATA% の中）
const OLD_FOLDER: &str = "rekordbox-setlist-recorder";
/// 写している途中のフォルダ（%APPDATA% の中。写し終えたら今の名前に変える）
const PARTIAL_FOLDER: &str = ".mixliner-importing";
/// 写すファイルとフォルダ。ログと crash.log は写さない
const FILES: &[&str] = &["settings.json", "key.dpapi", WINDOW_FILE];
const FOLDERS: &[&str] = &["templates", LIBRARY_DIR];
/// 取り込みの途中で残ったフォルダ（app/library.rs）の頭。写さない
const UNFINISHED_PREFIX: &str = ".importing-";

/// 前の名前の設定があれば写す。写したら true。開発用に保存先を変えているときは何もしない。
pub fn migrate_user_data() -> io::Result<bool> {
    let base = runtime::app_data_dir();
    let target = base.join(runtime::APP_FOLDER);
    if runtime::user_data_dir() != target {
        return Ok(false);
    }
    migrate_folder(&base.join(OLD_FOLDER), &target, &base.join(PARTIAL_FOLDER))
}

fn migrate_folder(old: &Path, target: &Path, partial: &Path) -> io::Result<bool> {
    if target.exists() || !old.is_dir() {
        return Ok(false);
    }
    // 前に途中で止まった残り
    if partial.exists() {
        fs::remove_dir_all(partial)?;
    }
    let result = copy_items(old, partial).and_then(|()| rename_with_retry(partial, target));
    if result.is_err() {
        let _ = fs::remove_dir_all(partial);
    }
    result.map(|()| true)
}

fn copy_items(old: &Path, partial: &Path) -> io::Result<()> {
    fs::create_dir_all(partial)?;
    for name in FILES {
        let from = old.join(name);
        if from.is_file() {
            fs::copy(from, partial.join(name))?;
        }
    }
    for name in FOLDERS {
        let from = old.join(name);
        if from.is_dir() {
            copy_folder(&from, &partial.join(name))?;
        }
    }
    Ok(())
}

/// フォルダを中身ごと写す。リンクはたどらない。
fn copy_folder(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if !name.to_string_lossy().starts_with(UNFINISHED_PREFIX) {
                copy_folder(&entry.path(), &to.join(&name))?;
            }
        } else if kind.is_file() {
            fs::copy(entry.path(), to.join(&name))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    struct Dirs {
        _root: tempfile::TempDir,
        old: PathBuf,
        target: PathBuf,
        partial: PathBuf,
    }

    impl Dirs {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let base = root.path().to_path_buf();
            Dirs {
                old: base.join(OLD_FOLDER),
                target: base.join(runtime::APP_FOLDER),
                partial: base.join(PARTIAL_FOLDER),
                _root: root,
            }
        }

        fn run(&self) -> io::Result<bool> {
            migrate_folder(&self.old, &self.target, &self.partial)
        }
    }

    fn put(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn fill(old: &Path) {
        put(old.join("settings.json"), "{\"djName\":\"DJ\"}");
        put(old.join("key.dpapi"), "encrypted");
        put(old.join("window.json"), "{}");
        put(old.join("templates").join("mine.html"), "<html>");
        put(old.join("library").join("a").join("data.json"), "{}");
        put(
            old.join("library").join("a").join("artwork").join("1.jpg"),
            "jpg",
        );
        put(old.join("library").join(".importing-b").join("x"), "x");
        put(old.join("logs").join("rsr.log"), "log");
        put(old.join("crash.log"), "crash");
    }

    /// 中のファイルすべて（相対パス -> 中身）
    fn files(root: &Path) -> BTreeMap<String, String> {
        fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    let name = path.strip_prefix(root).unwrap().to_string_lossy();
                    out.insert(name.replace('\\', "/"), fs::read_to_string(&path).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(root, root, &mut out);
        out
    }

    #[test]
    fn copies_user_data_and_leaves_the_old_folder() {
        let dirs = Dirs::new();
        fill(&dirs.old);
        let before = files(&dirs.old);
        assert!(dirs.run().unwrap());
        let copied = files(&dirs.target);
        let names: Vec<&str> = copied.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "key.dpapi",
                "library/a/artwork/1.jpg",
                "library/a/data.json",
                "settings.json",
                "templates/mine.html",
                "window.json",
            ]
        );
        for (name, text) in &copied {
            assert_eq!(before.get(name), Some(text), "{name}");
        }
        assert_eq!(files(&dirs.old), before);
        assert!(!dirs.partial.exists());
    }

    #[test]
    fn existing_folder_is_never_overwritten() {
        let dirs = Dirs::new();
        fill(&dirs.old);
        put(dirs.target.join("settings.json"), "new");
        assert!(!dirs.run().unwrap());
        assert_eq!(files(&dirs.target).len(), 1);
        assert_eq!(files(&dirs.target)["settings.json"], "new");
    }

    #[test]
    fn does_nothing_without_the_old_folder() {
        let dirs = Dirs::new();
        assert!(!dirs.run().unwrap());
        assert!(!dirs.target.exists());
        assert!(!dirs.partial.exists());
    }

    #[test]
    fn leftovers_of_an_interrupted_copy_are_discarded() {
        let dirs = Dirs::new();
        fill(&dirs.old);
        put(dirs.partial.join("settings.json"), "half");
        put(dirs.partial.join("stale.txt"), "stale");
        assert!(dirs.run().unwrap());
        let copied = files(&dirs.target);
        assert_eq!(copied["settings.json"], "{\"djName\":\"DJ\"}");
        assert!(!copied.contains_key("stale.txt"));
    }

    #[test]
    fn failure_leaves_no_target() {
        let dirs = Dirs::new();
        fill(&dirs.old);
        // 途中のフォルダの場所にファイルがあると、写し始められない
        put(dirs.partial.clone(), "file");
        assert!(dirs.run().is_err());
        assert!(!dirs.target.exists());
        assert_eq!(files(&dirs.old).len(), 9);
    }
}
