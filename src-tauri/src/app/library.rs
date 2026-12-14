//! 取り込んだデータ一式（userData/library/<id>/）。
//!
//! 「データを取り込む…」で選んだフォルダから、data.json（バイト単位でそのまま）と、曲が使うアートワークを写す。
//! 写したものは変えない。rekordbox の履歴の写しではなく、ユーザーが取り込んだものだけを持つ
//! （DB の履歴は毎回 master.db から読む。AGENTS.md の「記録の持ち方」）。
//! 一覧の出どころを取り込んだデータに切り替えるのは open_library と import_bundle だけ。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::bundle::{create_fresh_dir, BUNDLE_ARTWORK_DIR, BUNDLE_DATA_FILE};
use super::imported::{bundle_from, parse_bundle, read_bundle, read_data_text};
use super::{fail, Application, Origin, WindowKind};
use crate::artwork::ArtworkLoader;
use crate::json_file::write_file_atomic;
use crate::logs;
use crate::rb::paths::nt_dirname;
use crate::sync::lock;

/// userData の中の、取り込んだデータの置き場所
pub const LIBRARY_DIR: &str = "library";
/// フォルダを選ぶダイアログの見出し
const DIALOG_TITLE: &str = "取り込むフォルダを選ぶ（書き出した rsr-data_… のフォルダ）";
/// 選んだフォルダの名前が使えないときの名前
const FALLBACK_NAME: &str = "rsr-data";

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

/// source のアートワークのうち、曲が使うものを target/artwork へ写す
fn copy_artwork(
    source: &ArtworkLoader,
    paths: &[Option<String>],
    target: &Path,
) -> std::io::Result<Copied> {
    let dir = target.join(BUNDLE_ARTWORK_DIR);
    // 相対パス -> 写せたか
    let mut done: HashMap<&str, bool> = HashMap::new();
    let mut written: HashSet<&str> = HashSet::new();
    let mut unreadable = 0;
    for relative in paths.iter().flatten() {
        let relative = relative.as_str();
        let ok = match done.get(relative) {
            Some(ok) => *ok,
            None => {
                let ok = match (artwork_file_name(relative), source.bytes(Some(relative))) {
                    (Some(name), Some((data, _))) => {
                        if written.is_empty() {
                            fs::create_dir(&dir)?;
                        }
                        write_file_atomic(dir.join(name), &data)?;
                        written.insert(name);
                        true
                    }
                    _ => false,
                };
                done.insert(relative, ok);
                ok
            }
        };
        if !ok {
            unreadable += 1;
        }
    }
    Ok(Copied { unreadable })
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
                match self.copy_into_library(source, &text, &paths) {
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

    /// library の中に新しいフォルダを作り、アートワーク、data.json の順に写す（data.json は最後。
    /// 途中で失敗したフォルダには data.json が無く、一覧に出ない）。失敗したら作ったフォルダを消す
    fn copy_into_library(
        &self,
        source: &Path,
        text: &str,
        paths: &[Option<String>],
    ) -> Result<(PathBuf, Copied), &'static str> {
        let root = self.library_dir();
        let folder = match fs::create_dir_all(&root)
            .and_then(|()| create_fresh_dir(&root, &entry_base_name(source)))
        {
            Ok(folder) => folder,
            Err(_) => {
                logs::failure("library.folder", Some("OSError"));
                return Err("write_failed");
            }
        };
        let loader = ArtworkLoader::new(Some(source.to_string_lossy().into_owned()));
        let copied = copy_artwork(&loader, paths, &folder).and_then(|copied| {
            write_file_atomic(folder.join(BUNDLE_DATA_FILE), text).map(|()| copied)
        });
        match copied {
            Ok(copied) => Ok((folder, copied)),
            Err(_) => {
                logs::failure("library.write", Some("OSError"));
                let _ = fs::remove_dir_all(&folder);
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

    /// 取り込んだデータを消す。出していれば rekordbox の DB の一覧に戻す（戻したら switched: true）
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
            return fail("delete_failed");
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
        for good in ["rsr-data_2026-11", "rsr-data_2026-11_2", "セット 1"] {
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
            entry_base_name(Path::new(r"C:\x\rsr-data_2026-11")),
            "rsr-data_2026-11"
        );
        assert_eq!(entry_base_name(Path::new(r"C:\")), FALLBACK_NAME);
    }
}
