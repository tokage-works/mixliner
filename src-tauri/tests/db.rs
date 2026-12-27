//! rb/db.rs の試験（DB の開き方）。架空の DB のみ。
//!
//! 確かめること：rekordbox の終了後に -wal と -shm を作らない、暗号化された DB を鍵で開ける、
//! 違う鍵、存在しないファイル。

mod common;

use std::path::Path;

use common::{build_closed_fixture, build_fixture, file_names, random_key, DAY1, DAY2};
use mixliner_lib::history::{list_sessions, list_tracks_in_range, list_tracks_in_session};
use mixliner_lib::rb::db::{
    open_database, verify_key, wal_present, DbError, DbErrorKind, VerifyKey,
};
use rusqlite::ffi;
use tempfile::TempDir;

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// 全ファイル（サブフォルダの中も）の相対パス
fn tree(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let rel = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\u{5c}', "/");
            out.push(rel);
            if path.is_dir() {
                walk(base, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// 開いて、セッションと曲を全部読む
fn read_everything(path: &Path, key: Option<&str>) -> usize {
    let db = open_database(&path_text(path), key).unwrap();
    let sessions = list_sessions(&db).unwrap();
    let mut total = 0;
    for session in &sessions {
        total += list_tracks_in_session(&db, session.history_id.as_deref())
            .unwrap()
            .len();
    }
    let from = chrono::DateTime::from_timestamp(0, 0).unwrap();
    let to = chrono::DateTime::from_timestamp(4_000_000_000, 0).unwrap();
    total += list_tracks_in_range(&db, from, to).unwrap().len();
    assert!(!sessions.is_empty());
    total
}

#[test]
fn reads_after_rekordbox_quit_without_creating_files() {
    for key in [None, Some(random_key())] {
        let dir = TempDir::new().unwrap();
        let key = key.as_deref();
        let path = build_closed_fixture(&dir.path().join("fx"), key);
        assert!(!wal_present(&path_text(&path)));
        // 終了後の状態。master.db だけがある
        let folder = path.parent().unwrap();
        let names: Vec<String> = file_names(folder)
            .into_iter()
            .filter(|n| n.starts_with("master.db"))
            .collect();
        assert_eq!(names, vec!["master.db"]);
        let before = tree(dir.path());

        // immutable=1 で開くので、読んでも -wal も -shm も作らない
        let total = read_everything(&path, key);
        assert_eq!(total, (9 + 4 + 1 + 1) + (9 + 4 + 1 + 1));
        assert_eq!(tree(dir.path()), before);

        // もう一度読んでも変わらない
        read_everything(&path, key);
        assert_eq!(tree(dir.path()), before);
    }
}

#[test]
fn closed_and_open_fixtures_give_the_same_sessions() {
    // rekordbox の起動中（-wal あり）と終了後（-wal なし）で、同じ内容が読める
    let dir = TempDir::new().unwrap();
    let live = build_fixture(&dir.path().join("live"), None);
    let closed = build_closed_fixture(&dir.path().join("closed"), None);
    assert!(wal_present(&path_text(&live)));
    assert!(!wal_present(&path_text(&closed)));
    let live_db = open_database(&path_text(&live), None).unwrap();
    let closed_db = open_database(&path_text(&closed), None).unwrap();
    assert_eq!(
        list_sessions(&live_db).unwrap(),
        list_sessions(&closed_db).unwrap()
    );
    assert_eq!(
        list_tracks_in_session(&live_db, Some(DAY1)).unwrap(),
        list_tracks_in_session(&closed_db, Some(DAY1)).unwrap()
    );
    assert_eq!(
        list_tracks_in_session(&live_db, Some(DAY2)).unwrap().len(),
        list_tracks_in_session(&closed_db, Some(DAY2))
            .unwrap()
            .len()
    );
}

#[test]
fn encrypted_db_opens_with_key_and_rejects_wrong_or_missing_key() {
    let dir = TempDir::new().unwrap();
    let key = random_key();
    let path = build_fixture(&dir.path().join("enc"), Some(&key));
    let text = path_text(&path);
    assert!(open_database(&text, Some(&key)).is_ok());

    let wrong = random_key();
    let err = open_database(&text, Some(&wrong)).unwrap_err();
    assert_eq!(err.kind, DbErrorKind::NotADb);
    // 鍵なしで開いても NOTADB
    assert_eq!(
        open_database(&text, None).unwrap_err().kind,
        DbErrorKind::NotADb
    );

    assert_eq!(verify_key(&text, &key), VerifyKey::Ok);
    assert_eq!(verify_key(&text, &wrong), VerifyKey::WrongKey);
    // 鍵がエラーの表示に出ない
    let shown = format!("{err} {err:?}");
    assert!(!shown.contains(&key) && !shown.contains(&wrong));
}

#[test]
fn right_key_opens_again_after_a_wrong_key_and_another_db() {
    // 導いた鍵を 1 つだけ覚える（rb/kdf.rs）。違う鍵や別の DB の後でも、取り違えない
    let dir = TempDir::new().unwrap();
    let (key, other_key) = (random_key(), random_key());
    let path = path_text(&build_closed_fixture(&dir.path().join("a"), Some(&key)));
    let other = path_text(&build_closed_fixture(
        &dir.path().join("b"),
        Some(&other_key),
    ));
    for _ in 0..2 {
        assert_eq!(verify_key(&path, &key), VerifyKey::Ok);
        assert_eq!(verify_key(&path, &key), VerifyKey::Ok);
        assert_eq!(verify_key(&path, &other_key), VerifyKey::WrongKey);
        assert_eq!(verify_key(&other, &other_key), VerifyKey::Ok);
        assert_eq!(verify_key(&other, &key), VerifyKey::WrongKey);
    }
}

#[test]
fn encrypted_db_after_quit_opens_with_key() {
    let dir = TempDir::new().unwrap();
    let key = random_key();
    let path = build_closed_fixture(&dir.path().join("enc"), Some(&key));
    let before = tree(dir.path());
    let text = path_text(&path);
    assert_eq!(verify_key(&text, &key), VerifyKey::Ok);
    assert_eq!(verify_key(&text, &random_key()), VerifyKey::WrongKey);
    assert_eq!(read_everything(&path, Some(&key)), 30);
    assert_eq!(tree(dir.path()), before);
}

#[test]
fn key_with_single_quote_is_escaped() {
    let dir = TempDir::new().unwrap();
    let key = format!("{}'x''y", &random_key()[..8]);
    let path = build_fixture(&dir.path().join("enc"), Some(&key));
    assert_eq!(verify_key(&path_text(&path), &key), VerifyKey::Ok);
    assert_eq!(
        verify_key(&path_text(&path), "other'key"),
        VerifyKey::WrongKey
    );
}

#[test]
fn missing_file_is_an_error_and_creates_nothing() {
    let dir = TempDir::new().unwrap();
    let missing = dir.path().join("none").join("master.db");
    let err = open_database(&path_text(&missing), None).unwrap_err();
    assert_eq!(err.kind, DbErrorKind::Other);
    assert_eq!(
        verify_key(&path_text(&missing), &random_key()),
        VerifyKey::Unavailable
    );
    assert!(tree(dir.path()).is_empty());
    // フォルダはあるがファイルがない場合も、作らない
    let missing = dir.path().join("master.db");
    assert_eq!(
        open_database(&path_text(&missing), None).unwrap_err().kind,
        DbErrorKind::Other
    );
    assert!(tree(dir.path()).is_empty());
}

#[test]
fn not_a_database_file_is_reported() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("master.db");
    std::fs::write(&path, vec![b'x'; 4096]).unwrap();
    let err = open_database(&path_text(&path), None).unwrap_err();
    assert_eq!(err.kind, DbErrorKind::NotADb);
    assert_eq!(
        verify_key(&path_text(&path), &random_key()),
        VerifyKey::WrongKey
    );
}

#[test]
fn paths_with_special_characters_open() {
    // ? は Windows のファイル名に使えないので、ここでは扱わない（URI の組み立ては db.rs の単体試験）
    let mut name = String::from("a b#c%d%25e 日本語 [x]&y=z;+");
    if !cfg!(windows) {
        name.push('?');
    }
    for closed in [false, true] {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join(&name);
        let path = if closed {
            build_closed_fixture(&root, None)
        } else {
            build_fixture(&root, None)
        };
        assert_eq!(wal_present(&path_text(&path)), !closed);
        let before = tree(dir.path());
        assert_eq!(read_everything(&path, None), 30);
        if closed {
            assert_eq!(tree(dir.path()), before);
        }
    }
}

#[test]
fn relative_paths_with_dots_open() {
    let dir = TempDir::new().unwrap();
    let path = build_closed_fixture(&dir.path().join("fx"), None);
    // .. を含むパスも、Python の os.path.abspath と同じく整えて開く
    let tricky = path
        .parent()
        .unwrap()
        .join("..")
        .join("fx")
        .join("master.db");
    assert_eq!(read_everything(&tricky, None), 30);
}

#[test]
fn connection_is_read_only() {
    for closed in [false, true] {
        let dir = TempDir::new().unwrap();
        let path = if closed {
            build_closed_fixture(&dir.path().join("fx"), None)
        } else {
            build_fixture(&dir.path().join("fx"), None)
        };
        let before = tree(dir.path());
        let db = open_database(&path_text(&path), None).unwrap();
        // 書き込みは拒否される
        assert!(db
            .execute_batch("CREATE TABLE should_not_exist (x)")
            .is_err());
        assert!(db.execute_batch("DELETE FROM djmdSongHistory").is_err());
        let count: i64 = db
            .query_row("SELECT count(*) FROM djmdSongHistory", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 16);
        drop(db);
        if closed {
            assert_eq!(tree(dir.path()), before);
        }
    }
}

#[test]
fn error_kinds_map_from_sqlite_codes() {
    let from_code = |code: i32| {
        let err = rusqlite::Error::SqliteFailure(ffi::Error::new(code), Some("secret text".into()));
        DbError::from_sqlite(&err).kind
    };
    assert_eq!(from_code(ffi::SQLITE_NOTADB), DbErrorKind::NotADb);
    assert_eq!(from_code(ffi::SQLITE_BUSY), DbErrorKind::Busy);
    assert_eq!(from_code(ffi::SQLITE_BUSY_RECOVERY), DbErrorKind::Busy);
    assert_eq!(from_code(ffi::SQLITE_BUSY_SNAPSHOT), DbErrorKind::Busy);
    assert_eq!(from_code(ffi::SQLITE_LOCKED), DbErrorKind::Busy);
    assert_eq!(from_code(ffi::SQLITE_LOCKED_SHAREDCACHE), DbErrorKind::Busy);
    assert_eq!(from_code(ffi::SQLITE_CANTOPEN), DbErrorKind::Other);
    assert_eq!(from_code(ffi::SQLITE_CORRUPT), DbErrorKind::Other);
    assert_eq!(from_code(ffi::SQLITE_READONLY), DbErrorKind::Other);
    assert_eq!(
        DbError::from_sqlite(&rusqlite::Error::QueryReturnedNoRows).kind,
        DbErrorKind::Other
    );
    // 本文を持たない
    let err = DbError {
        kind: DbErrorKind::Busy,
    };
    assert!(!format!("{err} {err:?}").contains("secret"));
}
