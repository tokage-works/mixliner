//! master.db を読み取り専用で開く。
//!
//! 開き方は Now Playing（姉妹ツール）と共通で、そちらで実 DB のコピーを使って確かめた。
//!
//! このモジュールが実 DB を開く唯一の場所（`open_database`）。
//! 書き込み系の SQL と、鍵、表の情報、読み取りのキャッシュの大きさ以外の PRAGMA は使わない。
//! エラーは種類（`DbErrorKind`）だけを扱い、SQLite のメッセージ本文は外へ出さない
//! （本文に鍵やパスが入る可能性があるため）。

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OpenFlags};

use super::kdf::pragma_key;

/// 開くときに待つ時間（Python 版の timeout=5.0）
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// 読んだページを持っておく量（8 MB。既定は 2 MB）。1 年分の曲のように広く読むとき、同じページを
/// 読み直して復号し直す回数が減る。この接続のメモリだけの設定で、ファイルには書かない
const CACHE_SIZE_SQL: &str = "PRAGMA cache_size=-8000";

/// -wal があるか。rekordbox の起動中はある。
pub fn wal_present(path: &str) -> bool {
    Path::new(&format!("{path}-wal")).exists()
}

/// Python の `urllib.parse.quote(text, safe="/:")` と同じパーセントエンコード。
/// 英数字と `_.-~` と `/` `:` 以外は、UTF-8 のバイトごとに `%XX`（大文字）にする。
fn quote_path(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-' | b'~' | b'/' | b':') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Python の `os.path.abspath` に当たる絶対パス（`..` などは整える）
fn absolute_path(path: &str) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path))
}

/// mode=ro の URI にする。? や # などはパーセントエンコードする。
///
/// immutable のときは immutable=1 を付ける。SQLite は WAL もロックも使わず、
/// 本体のファイルだけを読む。-wal / -shm を作らない。
fn readonly_uri(path: &str, immutable: bool) -> String {
    let mut posix = absolute_path(path).to_string_lossy().replace('\u{5c}', "/");
    if !posix.starts_with('/') {
        // Windows のドライブ指定（C:/...）は file:///C:/... の形にする
        posix.insert(0, '/');
    }
    let uri = format!("file://{}?mode=ro", quote_path(&posix));
    if immutable {
        format!("{uri}&immutable=1")
    } else {
        uri
    }
}

/// エラーの種類。SQLite の本文は持たない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbErrorKind {
    /// SQLITE_NOTADB（鍵が違う、または DB でない）
    NotADb,
    /// SQLITE_BUSY* と SQLITE_LOCKED*
    Busy,
    /// それ以外（ファイルがない、壊れている、など）
    Other,
}

/// DB を開く・読むときのエラー。種類だけを持つ。
#[derive(Debug)]
pub struct DbError {
    pub kind: DbErrorKind,
}

impl DbError {
    /// rusqlite のエラーから種類だけを取り出す。本文は捨てる。
    pub fn from_sqlite(err: &rusqlite::Error) -> Self {
        let kind = match err.sqlite_error_code() {
            Some(ErrorCode::NotADatabase) => DbErrorKind::NotADb,
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => DbErrorKind::Busy,
            _ => DbErrorKind::Other,
        };
        DbError { kind }
    }
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self.kind {
            DbErrorKind::NotADb => "database is not readable (wrong key or not a database)",
            DbErrorKind::Busy => "database is busy",
            DbErrorKind::Other => "database error",
        };
        f.write_str(text)
    }
}

impl std::error::Error for DbError {}

/// master.db を読み取り専用で開く唯一の場所。
///
/// key が None のときは平文の開発用フィクスチャとして開く。
/// ファイルがなければエラーになる。
///
/// -wal がないとき（rekordbox の終了後）は immutable=1 で開く。普通に開くと、
/// 読み取り専用でも -wal と -shm が作られて残るため。rekordbox は終了時に WAL を
/// 本体へ書き戻して -wal を消すので、本体だけで最新の内容を読める。
pub fn open_database(path: &str, key: Option<&str>) -> Result<Connection, DbError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    // 鍵の導出（数十 ms かかりうる。kdf.rs）は、-wal を確かめるより前に済ませる。確かめてから最初の
    // クエリまでの間に時間のかかる処理を挟むと、その間に rekordbox が終了したとき -wal と -shm を作りうる
    let key = key.map(|key| pragma_key(path, key));
    let db = connect_readonly(path, &wal_present, |uri| {
        Connection::open_with_flags(uri, flags).map_err(|e| DbError::from_sqlite(&e))
    })?;
    // 失敗したときは db が捨てられて閉じる
    db.busy_timeout(BUSY_TIMEOUT)
        .map_err(|e| DbError::from_sqlite(&e))?;
    if let Some(key) = key {
        db.execute_batch(&format!("PRAGMA key='{}'", key.replace('\'', "''")))
            .map_err(|e| DbError::from_sqlite(&e))?;
    }
    // 鍵が違うとここで SQLITE_NOTADB になる
    db.query_row("SELECT count(*) FROM sqlite_master", [], |row| {
        row.get::<_, i64>(0)
    })
    .map_err(|e| DbError::from_sqlite(&e))?;
    db.execute_batch(CACHE_SIZE_SQL)
        .map_err(|e| DbError::from_sqlite(&e))?;
    Ok(db)
}

/// -wal の有無で開き方を決めて connect に URI を渡す。
///
/// -wal があるとして immutable なしで開いたときは、最初のクエリの前（SQLite が -wal と
/// -shm を開く前）にもう一度 -wal を確かめる。見てから開くまでの間に rekordbox が
/// 終了して -wal が消えていたら、そのまま読むと -wal と -shm を作りうるので、
/// 閉じて immutable=1 で開き直す。逆（開いた後に -wal ができた）は source.rs が読み直す。
fn connect_readonly<C>(
    path: &str,
    wal_present: &dyn Fn(&str) -> bool,
    connect: impl Fn(String) -> Result<C, DbError>,
) -> Result<C, DbError> {
    if !wal_present(path) {
        return connect(readonly_uri(path, true));
    }
    let db = connect(readonly_uri(path, false))?;
    if wal_present(path) {
        return Ok(db);
    }
    drop(db);
    connect(readonly_uri(path, true))
}

/// 鍵で実 DB を開けるかの結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyKey {
    Ok,
    WrongKey,
    Unavailable,
}

/// 鍵で実 DB を開けるか確認する。エラー本文は扱わず種類だけで判定する。
pub fn verify_key(path: &str, key: &str) -> VerifyKey {
    match open_database(path, Some(key)) {
        Ok(_) => VerifyKey::Ok,
        Err(err) if err.kind == DbErrorKind::NotADb => VerifyKey::WrongKey,
        Err(_) => VerifyKey::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_matches_python() {
        // Python: quote("/C:/a b/c?d#e%f/日本_.-~", safe="/:")
        assert_eq!(
            quote_path("/C:/a b/c?d#e%f/日本_.-~"),
            "/C:/a%20b/c%3Fd%23e%25f/%E6%97%A5%E6%9C%AC_.-~"
        );
    }

    #[test]
    fn uri_has_mode_ro_and_immutable() {
        let plain = readonly_uri("C:/x/master.db", false);
        assert!(plain.starts_with("file:///C:/x/master.db?mode=ro"));
        assert!(!plain.contains("immutable"));
        assert!(readonly_uri("C:/x/master.db", true).ends_with("?mode=ro&immutable=1"));
    }

    #[test]
    fn error_kinds_are_mapped_without_text() {
        let err = DbError {
            kind: DbErrorKind::NotADb,
        };
        assert!(!format!("{err} {err:?}").contains('\''));
        let missing = open_database("C:/no-such-dir-mixliner/master.db", None).unwrap_err();
        assert_eq!(missing.kind, DbErrorKind::Other);
    }

    /// connect_readonly に、-wal の有無の答えを順に返す関数を渡し、開いた URI を記録する。
    fn connect_with(answers: &[bool]) -> (Result<String, DbError>, Vec<String>, usize) {
        use std::cell::{Cell, RefCell};
        let asked = Cell::new(0usize);
        let opened = RefCell::new(Vec::new());
        let wal = |_: &str| {
            let index = asked.get();
            asked.set(index + 1);
            answers[index]
        };
        let result = connect_readonly("C:/x/master.db", &wal, |uri| {
            opened.borrow_mut().push(uri.clone());
            Ok(uri)
        });
        (result, opened.into_inner(), asked.get())
    }

    #[test]
    fn opens_immutable_without_wal() {
        let (result, opened, asked) = connect_with(&[false]);
        assert!(result.unwrap().ends_with("&immutable=1"));
        assert_eq!(opened.len(), 1);
        assert_eq!(asked, 1);
    }

    #[test]
    fn keeps_plain_mode_when_wal_stays() {
        let (result, opened, asked) = connect_with(&[true, true]);
        assert!(!result.unwrap().contains("immutable"));
        assert_eq!(opened.len(), 1);
        assert_eq!(asked, 2);
    }

    #[test]
    fn reopens_immutable_when_wal_disappears_after_check() {
        // 見たときは -wal があったが、開いた直後には消えていた（rekordbox が終了した）
        let (result, opened, asked) = connect_with(&[true, false]);
        assert!(result.unwrap().ends_with("?mode=ro&immutable=1"));
        assert_eq!(opened.len(), 2);
        assert!(!opened[0].contains("immutable"));
        assert_eq!(asked, 2);
    }

    #[test]
    fn open_failure_is_returned_without_reopening() {
        let asked = std::cell::Cell::new(0usize);
        let wal = |_: &str| {
            asked.set(asked.get() + 1);
            true
        };
        let result: Result<(), DbError> = connect_readonly("C:/x/master.db", &wal, |_| {
            Err(DbError {
                kind: DbErrorKind::Busy,
            })
        });
        assert_eq!(result.unwrap_err().kind, DbErrorKind::Busy);
        assert_eq!(asked.get(), 1);
    }
}
