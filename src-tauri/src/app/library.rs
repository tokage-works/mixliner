//! 取り込んだデータ一式（userData/library/<id>/）。
//!
//! 「データを取り込む…」で選んだフォルダから、data.json（バイト単位でそのまま）と、曲が使うアートワークを写す。
//! 写したものは変えない。rekordbox の履歴の写しではなく、ユーザーが取り込んだものだけを持つ
//! （DB の履歴は毎回 master.db から読む。AGENTS.md の「記録の持ち方」）。
//! 一覧の出どころを取り込んだデータに切り替えるのは open_library と import_bundle だけ。
//!
//! 写す間は `.importing-<名前>` のフォルダに書き、すべて書けてから名前を変える。途中で終了しても
//! 一覧には出ず、次の取り込みの前に消す。アートワークは並べて読む（Dropbox のオンラインのみの
//! ファイルは、読むたびにダウンロードを待つため。1 枚ずつでは 100 枚で 1 分ほどかかった）。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::bundle::{create_fresh_dir, folder_names, BUNDLE_ARTWORK_DIR, BUNDLE_DATA_FILE};
use super::imported::{bundle_from, parse_bundle, read_bundle, read_data_text};
use super::{fail, Application, Origin, WindowKind};
use crate::artwork::ArtworkLoader;
use crate::json_file::{rename_with_retry, write_file_atomic};
use crate::logs;
use crate::rb::paths::nt_dirname;
use crate::sync::lock;

/// userData の中の、取り込んだデータの置き場所
pub const LIBRARY_DIR: &str = "library";
/// フォルダを選ぶダイアログの見出し
const DIALOG_TITLE: &str = "取り込むフォルダを選ぶ（書き出した mixliner-data_… のフォルダ）";
/// 選んだフォルダの名前が使えないときの名前
const FALLBACK_NAME: &str = "mixliner-data";
/// 写している途中のフォルダの名前の頭。is_entry_id が受けない（一覧に出ない）
const PARTIAL_PREFIX: &str = ".importing-";
/// アートワークを並べて読む数
const COPY_WORKERS: usize = 16;

/// 取り込んだデータ 1 つの要約（一覧に出す）
#[derive(Clone)]
pub(super) struct LibraryEntry {
    pub id: String,
    pub count: usize,
    pub dj_name: Option<String>,
    pub exported_at: Option<DateTime<Utc>>,
    pub month: Option<String>,
    /// 取り込んだ時刻（data.json の更新時刻。写したものは変えないので、取り込んだ時刻になる）
    pub imported_ms: i64,
    /// data.json の SHA-256。同じものを 2 回取り込まないために使う
    digest: [u8; 32],
}

/// 一覧の要約の覚え。id -> ((更新時刻 ns, 大きさ), 要約。読めなければ None)
pub(super) type LibraryCache = HashMap<String, ((u128, u64), Option<LibraryEntry>)>;

fn digest_of(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

/// 取り込んだデータの ID として受ける名前（library の中の 1 階層のフォルダ名）
fn is_entry_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && id != ".."
        && !id.contains(['/', '\\', ':', '\0'])
        && id.chars().count() <= 200
}

/// 選んだフォルダの名前から、取り込み先のフォルダの名前を決める
fn entry_base_name(folder: &Path) -> String {
    folder
        .file_name()
        .map(|name| name.to_string_lossy().trim().to_string())
        .filter(|name| is_entry_id(name))
        .unwrap_or_else(|| FALLBACK_NAME.to_string())
}

/// 写すアートワークの相対パス（`artwork/<名前>.jpg|png`）。bundle.rs が書く形だけを受ける
fn artwork_file_name(relative: &str) -> Option<&str> {
    let name = relative
        .strip_prefix(BUNDLE_ARTWORK_DIR)?
        .strip_prefix('/')?;
    let lower = name.to_ascii_lowercase();
    let image = lower.ends_with(".jpg") || lower.ends_with(".jpeg") || lower.ends_with(".png");
    (is_entry_id(name) && image).then_some(name)
}

/// data.json の更新時刻（ns）と大きさ
fn stamp_of(path: &Path) -> Option<(u128, u64)> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((modified.as_nanos(), meta.len()))
}

/// アートワークを写した結果
struct Copied {
    /// 写せなかった曲の数
    unreadable: usize,
}

/// 取り込みの進み具合。作ると (0, 0) にし、drop で消す（失敗や panic でも残らない）
struct Progress<'a>(&'a Mutex<Option<(usize, usize)>>);

impl<'a> Progress<'a> {
    fn start(slot: &'a Mutex<Option<(usize, usize)>>) -> Self {
        *lock(slot) = Some((0, 0));
        Self(slot)
    }

    /// 写した数を進める。並べて写すので、前より少ない数は捨てる
    fn set(&self, done: usize, total: usize) {
        let mut slot = lock(self.0);
        let done = match *slot {
            Some((before, before_total)) if before_total == total => before.max(done),
            _ => done,
        };
        *slot = Some((done, total));
    }
}

impl Drop for Progress<'_> {
    fn drop(&mut self) {
        *lock(self.0) = None;
    }
}

/// source のアートワークのうち、曲が使うものを target/artwork へ写す（並べて読む）
fn copy_artwork(
    source: &ArtworkLoader,
    paths: &[Option<String>],
    target: &Path,
    progress: &Progress,
) -> io::Result<Copied> {
    let dir = target.join(BUNDLE_ARTWORK_DIR);
    // 曲が使うアートワーク（同じものは 1 回だけ読む）
    let mut seen: HashSet<&str> = HashSet::new();
    let unique: Vec<&str> = paths
        .iter()
        .flatten()
        .map(String::as_str)
        .filter(|relative| seen.insert(relative))
        .collect();
    if unique
        .iter()
        .any(|relative| artwork_file_name(relative).is_some())
    {
        fs::create_dir(&dir)?;
    }
    let total = unique.len();
    progress.set(0, total);
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    // 1 つの作業の流れ：次の画像を取り、読めたら写す。書けなければ全体を止める
    let work = || -> io::Result<Vec<(usize, bool)>> {
        let mut results = Vec::new();
        while !failed.load(Ordering::Relaxed) {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(relative) = unique.get(index) else {
                break;
            };
            let ok = match (artwork_file_name(relative), source.bytes(Some(relative))) {
                (Some(name), Some((data, _))) => {
                    if let Err(err) = write_file_atomic(dir.join(name), &data) {
                        failed.store(true, Ordering::Relaxed);
                        return Err(err);
                    }
                    true
                }
                _ => false,
            };
            results.push((index, ok));
            progress.set(done.fetch_add(1, Ordering::Relaxed) + 1, total);
        }
        Ok(results)
    };
    let workers = COPY_WORKERS.min(total);
    let results = std::thread::scope(|scope| -> io::Result<Vec<(usize, bool)>> {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let handle = std::thread::Builder::new()
                .name("library-copy".to_string())
                .spawn_scoped(scope, work);
            match handle {
                Ok(handle) => handles.push(handle),
                Err(err) => {
                    failed.store(true, Ordering::Relaxed);
                    return Err(err);
                }
            }
        }
        let mut results = Vec::with_capacity(total);
        let mut error = None;
        for handle in handles {
            match handle.join() {
                Ok(Ok(part)) => results.extend(part),
                Ok(Err(err)) => error = error.or(Some(err)),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        error.map_or(Ok(results), Err)
    })?;
    let copied: HashSet<&str> = results
        .into_iter()
        .filter(|(_, ok)| *ok)
        .map(|(index, _)| unique[index])
        .collect();
    let unreadable = paths
        .iter()
        .flatten()
        .filter(|relative| !copied.contains(relative.as_str()))
        .count();
    Ok(Copied { unreadable })
}

/// 前の取り込みが途中で終わって残ったフォルダを消す（library_write を持って呼ぶ）
fn remove_partial_imports(root: &Path) {
    let Ok(items) = fs::read_dir(root) else {
        return;
    };
    for item in items.flatten() {
        let partial = item
            .file_name()
            .to_string_lossy()
            .starts_with(PARTIAL_PREFIX);
        if partial && item.path().is_dir() && fs::remove_dir_all(item.path()).is_err() {
            logs::failure("library.cleanup", Some("OSError"));
        }
    }
}

/// 写し終えたフォルダに、まだ無い名前（base、base_2…）を付ける
fn finish_partial(root: &Path, partial: &Path, base: &str) -> io::Result<PathBuf> {
    for name in folder_names(base) {
        let path = root.join(name);
        // 取り込みは library_write で 1 つずつなので、確かめてから変える間に作られることはない
        if fs::symlink_metadata(&path).is_ok() {
            continue;
        }
        rename_with_retry(partial, &path)?;
        return Ok(path);
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

impl Application {
    fn library_dir(&self) -> PathBuf {
        self.user_data.join(LIBRARY_DIR)
    }

    /// 取り込んだデータの一覧（取り込んだのが新しい順）。読めないフォルダは出さない
    fn scan_library(&self) -> Vec<LibraryEntry> {
        let root = self.library_dir();
        let Ok(items) = fs::read_dir(&root) else {
            return Vec::new();
        };
        let mut found: Vec<(String, (u128, u64))> = Vec::new();
        for item in items.flatten() {
            let id = item.file_name().to_string_lossy().into_owned();
            if !is_entry_id(&id) || !item.path().is_dir() {
                continue;
            }
            if let Some(stamp) = stamp_of(&item.path().join(BUNDLE_DATA_FILE)) {
                found.push((id, stamp));
            }
        }
        let mut entries = Vec::with_capacity(found.len());
        for (id, stamp) in found {
            let cached = lock(&self.library_cache)
                .get(&id)
                .filter(|(seen, _)| *seen == stamp)
                .map(|(_, entry)| entry.clone());
            // 読むのはロックの外で
            let entry = match cached {
                Some(entry) => entry,
                None => {
                    let entry = self.summarize(&root.join(&id), &id, stamp);
                    lock(&self.library_cache).insert(id.clone(), (stamp, entry.clone()));
                    entry
                }
            };
            entries.extend(entry);
        }
        entries.sort_by(|a, b| b.imported_ms.cmp(&a.imported_ms).then(a.id.cmp(&b.id)));
        entries
    }

    fn summarize(&self, folder: &Path, id: &str, stamp: (u128, u64)) -> Option<LibraryEntry> {
        let text = read_data_text(folder).ok()?;
        let parsed = parse_bundle(&text).ok()?;
        Some(LibraryEntry {
            id: id.to_string(),
            count: parsed.tracks.len(),
            dj_name: parsed.dj_name,
            exported_at: parsed.exported_at,
            month: parsed.month,
            imported_ms: i64::try_from(stamp.0 / 1_000_000).unwrap_or(i64::MAX),
            digest: digest_of(&text),
        })
    }

    /// 取り込んだデータの一覧
    pub fn list_library(&self) -> Value {
        let entries: Vec<Value> = self
            .scan_library()
            .iter()
            .map(|entry| {
                json!({
                    "id": entry.id,
                    "count": entry.count,
                    "djName": entry.dj_name,
                    "exportedAtMs": entry.exported_at.map(|at| at.timestamp_millis()),
                    "importedAtMs": entry.imported_ms,
                    "month": entry.month,
                })
            })
            .collect();
        json!({"ok": true, "entries": entries})
    }

    /// フォルダを尋ねてデータ一式を取り込み（userData/library へ写し）、一覧の出どころをそれに切り替える。
    /// 同じ data.json を取り込み済みなら、写さずにそれを開く（existed: true）。
    /// 返す month は、月で書き出したデータならその年月（画面はその月を開く）。
    pub fn import_bundle(&self) -> Value {
        let directory = lock(&self.state).last_save_dir.clone();
        let Some(chosen) = self
            .host
            .ask_folder(WindowKind::Main, &directory, DIALOG_TITLE)
            .filter(|path| !path.is_empty())
        else {
            return fail("cancelled");
        };
        // 画面は get_status の importing で進み具合を出す
        let progress = Progress::start(&self.import_progress);
        let source = Path::new(&chosen);
        // 写す前に、読めるデータかを確かめる
        let parsed = match read_data_text(source).and_then(|text| Ok((parse_bundle(&text)?, text)))
        {
            Ok(parsed) => parsed,
            Err(reason) => {
                if reason == "bundle_unreadable" {
                    logs::failure("library.read", Some("OSError"));
                }
                return fail(reason);
            }
        };
        let (parsed, text) = parsed;
        let digest = digest_of(&text);
        let mut warnings = Vec::new();
        if parsed.skipped > 0 {
            warnings.push(format!(
                "ID か時刻を読めない曲が {} 曲あったため、除きました。",
                parsed.skipped
            ));
        }

        // 取り込みと削除は 1 つずつ行う
        let _write = lock(&self.library_write);
        let existing = self
            .scan_library()
            .into_iter()
            .find(|entry| entry.digest == digest);
        let existed = existing.is_some();
        let folder = match existing {
            Some(entry) => self.library_dir().join(entry.id),
            None => {
                let paths: Vec<Option<String>> = parsed
                    .tracks
                    .iter()
                    .map(|track| track.image_path.clone())
                    .collect();
                match self.copy_into_library(source, &text, &paths, &progress) {
                    Ok((folder, copied)) => {
                        if copied.unreadable > 0 {
                            warnings.push(format!(
                                "アートワークを読めなかった曲が {} 曲あります（画像なしで取り込みました）。",
                                copied.unreadable
                            ));
                        }
                        folder
                    }
                    Err(reason) => return fail(reason),
                }
            }
        };
        let bundle = bundle_from(&folder, parsed);
        let result = json!({
            "ok": true,
            "id": bundle.name,
            "name": bundle.name,
            "count": bundle.tracks.len(),
            "month": bundle.month,
            "existed": existed,
            "warnings": warnings,
        });
        let mut state = lock(&self.state);
        state.view = Origin::Bundle(Arc::new(bundle));
        // 次に選ぶときは、選んだフォルダの並び（書き出したフォルダの親）から始める
        state.last_save_dir = nt_dirname(&chosen);
        result
    }

    /// library の中の途中のフォルダ（.importing-…）へアートワーク、data.json の順に写し、
    /// 終えてから名前を変える。失敗したら途中のフォルダを消す
    fn copy_into_library(
        &self,
        source: &Path,
        text: &str,
        paths: &[Option<String>],
        progress: &Progress,
    ) -> Result<(PathBuf, Copied), &'static str> {
        let root = self.library_dir();
        let base = entry_base_name(source);
        remove_partial_imports(&root);
        let partial = match fs::create_dir_all(&root)
            .and_then(|()| create_fresh_dir(&root, &format!("{PARTIAL_PREFIX}{base}")))
        {
            Ok(partial) => partial,
            Err(_) => {
                logs::failure("library.folder", Some("OSError"));
                return Err("write_failed");
            }
        };
        let loader = ArtworkLoader::new(Some(source.to_string_lossy().into_owned()));
        let copied = copy_artwork(&loader, paths, &partial, progress)
            .and_then(|copied| {
                write_file_atomic(partial.join(BUNDLE_DATA_FILE), text).map(|()| copied)
            })
            .and_then(|copied| Ok((finish_partial(&root, &partial, &base)?, copied)));
        match copied {
            Ok(done) => Ok(done),
            Err(_) => {
                logs::failure("library.write", Some("OSError"));
                let _ = fs::remove_dir_all(&partial);
                Err("write_failed")
            }
        }
    }

    /// 取り込んだデータを開き、一覧の出どころをそれに切り替える
    pub fn open_library(&self, id: &Value) -> Value {
        let Some(id) = self.known_entry(id) else {
            return fail("library_missing");
        };
        let bundle = match read_bundle(&self.library_dir().join(&id)) {
            Ok(bundle) => bundle,
            Err(reason) => return fail(reason),
        };
        let result = json!({
            "ok": true,
            "id": bundle.name,
            "name": bundle.name,
            "count": bundle.tracks.len(),
            "month": bundle.month,
        });
        lock(&self.state).view = Origin::Bundle(Arc::new(bundle));
        result
    }

    /// 取り込んだデータを消す。出していれば rekordbox の DB の一覧に戻す（戻したら switched: true）。
    /// 消すのに失敗しても、一部が消えているかもしれないので DB に戻したままにし、switched を返す
    pub fn delete_library(&self, id: &Value) -> Value {
        let Some(id) = self.known_entry(id) else {
            return fail("library_missing");
        };
        let _write = lock(&self.library_write);
        let switched = {
            let mut state = lock(&self.state);
            let showing = matches!(&state.view, Origin::Bundle(bundle) if bundle.name == id);
            if showing {
                state.view = Origin::Db;
            }
            showing
        };
        if fs::remove_dir_all(self.library_dir().join(&id)).is_err() {
            logs::failure("library.delete", Some("OSError"));
            let mut failed = fail("delete_failed");
            failed["switched"] = json!(switched);
            return failed;
        }
        lock(&self.library_cache).remove(&id);
        json!({"ok": true, "switched": switched})
    }

    /// 一覧にある取り込んだデータの ID か
    fn known_entry(&self, id: &Value) -> Option<String> {
        let id = id.as_str().filter(|id| is_entry_id(id))?;
        self.scan_library()
            .into_iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.id)
    }

    /// 取り込んだデータをやめて、rekordbox の DB の一覧に戻す。一覧に出している曲は、読み直すまで変えない
    pub fn close_bundle(&self) -> Value {
        lock(&self.state).view = Origin::Db;
        json!({"ok": true})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_ids_are_single_plain_names() {
        for good in [
            "mixliner-data_2026-11",
            "mixliner-data_2026-11_2",
            "セット 1",
        ] {
            assert!(is_entry_id(good), "{good}");
        }
        for bad in ["", ".", "..", ".hidden", "a/b", r"a\b", "C:x", "a\0b"] {
            assert!(!is_entry_id(bad), "{bad}");
        }
    }

    #[test]
    fn only_bundle_artwork_paths_are_copied() {
        assert_eq!(artwork_file_name("artwork/ab12.png"), Some("ab12.png"));
        assert_eq!(artwork_file_name("artwork/AB.JPG"), Some("AB.JPG"));
        for bad in [
            "artwork/../x.png",
            "artwork/a/b.png",
            "artwork/x.gif",
            "other/x.png",
            "../outside.png",
            "artwork/.png",
        ] {
            assert_eq!(artwork_file_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn base_name_falls_back_when_unusable() {
        assert_eq!(
            entry_base_name(Path::new(r"C:\x\mixliner-data_2026-11")),
            "mixliner-data_2026-11"
        );
        assert_eq!(entry_base_name(Path::new(r"C:\")), FALLBACK_NAME);
    }
}
