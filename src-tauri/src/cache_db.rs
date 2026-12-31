//! Mixliner が持つ、消して作り直せる SQLite キャッシュ。
//! 接続も書き込みもこのモジュールだけ。DJ ソフトの DB・鍵や画面からのパスは受け取らない。
//! キャッシュ側の失敗はすべて未保存・未取得として扱い、元ファイルを読む。
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

use rusqlite::{params, Connection, OpenFlags};
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};

use crate::file_history::Stamp;
use crate::runtime::{history_cache_dir, paths_overlap, resolve_path};
use crate::sync::lock;

const FILENAME: &str = "history.sqlite3";
const APP_ID: i64 = 0x4d584c43;
/// 読み取り方や保存する項目を変えたら上げる。以前の行は使わず読み直す。
const REVISION: u32 = 2;

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    VirtualDj,
    Traktor,
    Tags,
    HistoryDelay,
    PlayedStateDelay,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::VirtualDj => "virtualdj.history",
            Self::Traktor => "traktor.history",
            Self::Tags => "virtualdj.tags",
            Self::HistoryDelay => "virtualdj.seconds",
            Self::PlayedStateDelay => "traktor.seconds",
        }
    }
}

pub(crate) type Id = [u8; 32];

pub(crate) fn file_id(path: &Path) -> Id {
    Sha256::digest(path.as_os_str().as_encoded_bytes()).into()
}

#[derive(Clone, Copy)]
pub(crate) struct Key {
    id: Id,
    revision: Id,
}

impl Key {
    pub(crate) fn new(path: &Path, (time, size): Stamp, context: &[u8]) -> Self {
        let mut hash = Sha256::new();
        hash.update(REVISION.to_le_bytes());
        hash.update(
            time.duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                .to_le_bytes(),
        );
        hash.update(size.to_le_bytes());
        hash.update(context);
        Self {
            id: file_id(path),
            revision: hash.finalize().into(),
        }
    }

    fn checksum(self, kind: Kind, payload: &str) -> Id {
        let mut hash = Sha256::new();
        hash.update(kind.name());
        hash.update(self.id);
        hash.update(self.revision);
        hash.update(payload.as_bytes());
        hash.finalize().into()
    }
}

/// パース中や XML の読み取り中は DB のロックを取らず、変更分を後でまとめて反映する。
pub(crate) struct Entry {
    key: Key,
    payload: String,
}

impl Entry {
    pub(crate) fn encode(key: Key, value: &impl Serialize) -> Option<Self> {
        Some(Self {
            key,
            payload: serde_json::to_string(value).ok()?,
        })
    }
}

#[derive(Default)]
pub(crate) struct CacheDb {
    folder: Option<PathBuf>,
    connection: OnceLock<Option<Mutex<Connection>>>,
}

impl CacheDb {
    pub(crate) fn for_app(user_data: &Path, protected: &[Option<&Path>]) -> Arc<Self> {
        let folder = history_cache_dir(user_data);
        let resolved = resolve_path(&folder);
        let allowed = !protected
            .iter()
            .flatten()
            .any(|root| paths_overlap(&resolved, &resolve_path(root)));
        Arc::new(Self {
            folder: allowed.then_some(folder),
            ..Self::default()
        })
    }

    fn connection(&self) -> Option<&Mutex<Connection>> {
        self.connection
            .get_or_init(|| self.open().map(Mutex::new))
            .as_ref()
    }

    fn open(&self) -> Option<Connection> {
        let folder = self.folder.as_ref()?;
        if folder.is_symlink() {
            return None;
        }
        fs::create_dir_all(folder).ok()?;
        let path = folder.join(FILENAME);
        if path.is_symlink() {
            return None;
        }
        let fresh = match fs::metadata(&path) {
            Ok(info) => info.is_file() && info.len() == 0,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            _ => false,
        };
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let db = Connection::open_with_flags(&path, flags).ok()?;
        db.busy_timeout(Duration::from_millis(20)).ok()?;
        if fresh {
            db.execute_batch(include_str!("../sql/cache/init.sql"))
                .ok()?;
        }
        // 別の DB や新しい形式なら手を付けない。
        let read = |name| {
            db.pragma_query_value(None, name, |row| row.get::<_, i64>(0))
                .ok()
        };
        if read("application_id") != Some(APP_ID) || read("user_version") != Some(1) {
            return None;
        }
        Some(db)
    }

    pub(crate) fn load<T: DeserializeOwned>(&self, kind: Kind, key: Key) -> Option<T> {
        let (payload, checksum): (String, Vec<u8>) = lock(self.connection()?)
            .query_row(
                "SELECT payload, checksum FROM cache_entry WHERE kind=?1 AND file_id=?2 AND revision=?3",
                params![kind.name(), key.id, key.revision],
                |row| Ok((row.get(0)?, row.get(1)?)),
            ).ok()?;
        if key.checksum(kind, &payload) != checksum.as_slice() {
            return None;
        }
        serde_json::from_str(&payload).ok()
    }

    pub(crate) fn store(&self, kind: Kind, key: Key, value: &impl Serialize) {
        if let Some(entry) = Entry::encode(key, value) {
            self.refresh(kind, &[entry], None);
        }
    }

    /// 履歴の追加・修正と、見つからなくなった履歴の削除を 1 回のトランザクションにする。
    pub(crate) fn refresh(&self, kind: Kind, entries: &[Entry], keep: Option<&HashSet<Id>>) {
        let Some(db) = self.connection() else { return };
        let _ = Self::apply(&mut lock(db), kind, entries, keep);
    }

    fn apply(
        db: &mut Connection,
        kind: Kind,
        entries: &[Entry],
        keep: Option<&HashSet<Id>>,
    ) -> rusqlite::Result<()> {
        let tx = db.transaction()?;
        if let Some(keep) = keep {
            let mut list = tx.prepare("SELECT file_id FROM cache_entry WHERE kind=?1")?;
            let ids = list
                .query_map([kind.name()], |row| row.get::<_, Id>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for id in ids {
                if !keep.contains(&id) {
                    tx.execute(
                        include_str!("../sql/cache/forget.sql"),
                        params![kind.name(), id],
                    )?;
                }
            }
        }
        if !entries.is_empty() {
            let mut put = tx.prepare(include_str!("../sql/cache/store.sql"))?;
            for Entry { key, payload } in entries {
                put.execute(params![
                    kind.name(),
                    key.id,
                    key.revision,
                    payload,
                    key.checksum(kind, payload)
                ])?;
            }
        }
        tx.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample_key(name: &str, extra: &[u8]) -> Key {
        Key::new(
            Path::new(name),
            (UNIX_EPOCH + Duration::from_secs(23), 89),
            extra,
        )
    }

    #[test]
    fn private_cache_is_lazy_and_survives_restart_but_not_a_revision_change() {
        let tmp = tempdir().unwrap();
        let data = tmp.path().join("data");
        let file = data.join("cache").join(FILENAME);
        let key = sample_key("sample.nml", b"Asia/Tokyo");
        let db = CacheDb::for_app(&data, &[]);
        assert!(!file.exists());
        db.store(Kind::Traktor, key, &17);
        assert!(file.is_file());
        drop(db);
        let db = CacheDb::for_app(&data, &[]);
        assert_eq!(db.load::<i64>(Kind::Traktor, key), Some(17));
        assert_eq!(db.load::<i64>(Kind::VirtualDj, key), None);
        assert_eq!(
            db.load::<i64>(Kind::Traktor, sample_key("sample.nml", b"UTC")),
            None
        );
        assert_eq!(
            db.load::<i64>(Kind::Traktor, sample_key("new.nml", b"Asia/Tokyo")),
            None
        );
        db.refresh(Kind::Traktor, &[], Some(&HashSet::new()));
        assert_eq!(db.load::<i64>(Kind::Traktor, key), None);
    }

    #[test]
    fn cache_rejects_inconsistent_payloads_and_is_not_required() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let db = CacheDb::for_app(root, &[]);
        let key = sample_key("example", b"");
        db.store(Kind::HistoryDelay, key, &45);
        let wrong = key.checksum(Kind::HistoryDelay, "45");
        lock(db.connection().unwrap())
            .execute(
                include_str!("../sql/cache/store.sql"),
                params![Kind::HistoryDelay.name(), key.id, key.revision, "15", wrong],
            )
            .unwrap();
        assert_eq!(db.load::<i64>(Kind::HistoryDelay, key), None);
        db.store(Kind::HistoryDelay, key, &25);
        assert_eq!(db.load::<i64>(Kind::HistoryDelay, key), Some(25));
        drop(db);
        let file = root.join("cache").join(FILENAME);
        fs::remove_file(&file).unwrap();
        let db = CacheDb::for_app(root, &[]);
        assert_eq!(db.load::<i64>(Kind::HistoryDelay, key), None);
        db.store(Kind::HistoryDelay, key, &10);
        assert_eq!(db.load::<i64>(Kind::HistoryDelay, key), Some(10));
    }

    #[test]
    fn cache_does_not_write_to_an_input_directory_or_an_unrelated_database() {
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("fiction");
        let db = CacheDb::for_app(&home, &[Some(&home)]);
        assert!(db.connection().is_none());
        assert!(!home.exists());
        let folder = home.join("cache");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join(FILENAME);
        let foreign = Connection::open(&file).unwrap();
        foreign.pragma_update(None, "application_id", 12).unwrap();
        drop(foreign);
        let before = fs::read(&file).unwrap();
        let db = CacheDb::for_app(&home, &[]);
        assert!(db.connection().is_none());
        assert_eq!(fs::read(&file).unwrap(), before);
    }
}
