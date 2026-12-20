//! master.db の場所、鍵の解決をまとめ、読むたびに開いて閉じる。
//!
//! 画面からの呼び出しは別々のスレッドで来るので、読み取りは 1 つずつ順に行う。
//! 鍵は画面・ログ・エラーに出さない（鍵を持つ型には Debug を付けない）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::Connection;
use serde_json::{json, Value};

use crate::jscompat::{now_ms, py_strip};
use crate::logs;
use crate::rb::db::{open_database, verify_key, wal_present, DbError, DbErrorKind, VerifyKey};
use crate::rb::key::key_sources::fetch_candidates_for_url;
use crate::rb::key::options_json::{default_option_candidates, option_candidates_in};
use crate::rb::key::resolver::{KeyResolver, KeySource, ResolveFailure, VerifyResult};
use crate::rb::paths::PlatformEnv;
use crate::rb::schema::HistoryError;
use crate::secure_store::KeyStore;
use crate::sync::lock;

/// 鍵が違うと判定する SQLITE_NOTADB の連続回数（書き込み中の一時的な失敗と区別する）
pub const NOTADB_LIMIT: u32 = 3;

/// DB の開き方（パス、鍵）。試験では差し替える。
pub type OpenDb = Box<dyn Fn(&str, Option<&str>) -> Result<Connection, DbError> + Send + Sync>;

/// 読めなかった理由。画面へは reason だけを渡す。
///
/// reason は db_missing / key_unresolved / db_unreadable / key_error / schema_error / busy /
/// io_error。key_unresolved はどの鍵の候補でも DB を開けなかったとき、db_unreadable は
/// DB を読めず鍵が合っているかを判断できなかったとき（アクセス権、壊れている、など）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceError {
    pub reason: &'static str,
}

/// 読み取りの間だけ持つ状態。read が 1 つずつ進むので、この Mutex が直列化も担う。
struct ReadState {
    /// 検証に通った鍵（鍵を持つので Debug は付けない）
    key: Option<String>,
    not_a_db: u32,
}

/// status が読む状態。読み取りの最中でも読めるよう、別の Mutex に分ける。
struct StatusState {
    key_source: Option<KeySource>,
    last_error: Option<&'static str>,
    last_read_at: Option<i64>,
}

pub struct DbSource {
    db_path: Option<String>,
    plain: bool,
    key_store: Arc<dyn KeyStore>,
    open_db: OpenDb,
    resolver: KeyResolver,
    read_state: Mutex<ReadState>,
    status: Mutex<StatusState>,
    /// 鍵の取得（resolver）の最中なら true。status がロックなしで読む
    key_resolving: AtomicBool,
}

/// 鍵の取得の間だけ key_resolving を立てる。panic で抜けても下ろす。
struct ResolvingFlag<'a>(&'a AtomicBool);

impl<'a> ResolvingFlag<'a> {
    fn raise(flag: &'a AtomicBool) -> Self {
        flag.store(true, Ordering::SeqCst);
        ResolvingFlag(flag)
    }
}

impl Drop for ResolvingFlag<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl DbSource {
    pub fn new(
        db_path: Option<String>,
        plain: bool,
        key_store: Arc<dyn KeyStore>,
        key_sources: Vec<String>,
    ) -> Self {
        let resolver = KeyResolver::new(
            Box::new(default_option_candidates),
            Box::new(fetch_candidates_for_url),
            key_sources,
            Box::new(now_ms),
            None,
        );
        Self::with_parts(db_path, plain, key_store, resolver, Box::new(open_database))
    }

    /// new と同じだが、options.json の場所を env から決める。
    /// 試験で実環境の Pioneer のフォルダを読まないために使う。
    pub fn with_env(
        db_path: Option<String>,
        plain: bool,
        key_store: Arc<dyn KeyStore>,
        key_sources: Vec<String>,
        env: PlatformEnv,
    ) -> Self {
        let resolver = KeyResolver::new(
            Box::new(move || {
                let program_files = std::env::var("ProgramFiles").unwrap_or_default();
                option_candidates_in(&env, &program_files)
            }),
            Box::new(fetch_candidates_for_url),
            key_sources,
            Box::new(now_ms),
            None,
        );
        Self::with_parts(db_path, plain, key_store, resolver, Box::new(open_database))
    }

    /// 試験用：resolver と DB の開き方を差し替える。
    pub fn with_parts(
        db_path: Option<String>,
        plain: bool,
        key_store: Arc<dyn KeyStore>,
        resolver: KeyResolver,
        open_db: OpenDb,
    ) -> Self {
        if !plain {
            resolver.set_cached_key(key_store.load().as_deref());
        }
        DbSource {
            db_path,
            plain,
            key_store,
            open_db,
            resolver,
            read_state: Mutex::new(ReadState {
                key: None,
                not_a_db: 0,
            }),
            status: Mutex::new(StatusState {
                key_source: if plain {
                    Some(KeySource::PlainDev)
                } else {
                    None
                },
                last_error: None,
                last_read_at: None,
            }),
            key_resolving: AtomicBool::new(false),
        }
    }

    pub fn db_path(&self) -> Option<&str> {
        self.db_path.as_deref()
    }

    /// 画面へ渡す状態。キーの順は Python 版と同じ。
    pub fn status(&self) -> Value {
        let wal = match self.db_path.as_deref() {
            Some(path) if !path.is_empty() => wal_present(path),
            _ => false,
        };
        let state = lock(&self.status);
        json!({
            "dbPath": self.db_path,
            "walPresent": wal,
            "keySource": state.key_source.map(KeySource::as_str),
            "keyResolving": self.key_resolving.load(Ordering::SeqCst),
            "lastError": state.last_error,
            "lastReadAt": state.last_read_at,
        })
    }

    /// 手入力の鍵。次の読み取りで検証する。
    pub fn submit_key(&self, key: &str) {
        self.resolver.submit_manual_key(py_strip(key));
    }

    /// 鍵の取り直しの待ちを外す（人が読み直したとき）。
    pub fn retry_key_now(&self) {
        self.resolver.allow_retry_now();
    }

    /// 起動時に鍵を解決しておく（Now Playing の watcher と同じく、画面の操作を待たない）。
    pub fn prepare(&self) {
        let _ = self.read(|_db| Ok(()));
    }

    /// DB を開いて reader に渡し、閉じる。失敗すると SourceError。
    pub fn read<T>(
        &self,
        reader: impl Fn(&Connection) -> Result<T, HistoryError>,
    ) -> Result<T, SourceError> {
        let mut state = lock(&self.read_state);
        match self.read_locked(&mut state, &reader) {
            Ok(result) => {
                let mut status = lock(&self.status);
                status.last_error = None;
                status.last_read_at = Some(now_ms());
                Ok(result)
            }
            Err(err) => {
                lock(&self.status).last_error = Some(err.reason);
                Err(err)
            }
        }
    }

    fn read_locked<T>(
        &self,
        state: &mut ReadState,
        reader: &impl Fn(&Connection) -> Result<T, HistoryError>,
    ) -> Result<T, SourceError> {
        let path = match self.db_path.as_deref() {
            Some(path) if !path.is_empty() && std::path::Path::new(path).exists() => path,
            _ => {
                return Err(SourceError {
                    reason: "db_missing",
                })
            }
        };
        // -wal がないときは immutable=1 で開く（rb/db.rs）。読んでいる間に rekordbox が
        // 起動して -wal ができたら、本体が書き換わる途中を読んだかもしれないので読み直す。
        // 2 回目は -wal があるので普通に開く。
        let wal_before = wal_present(path);
        let mut result = self.read_once(state, path, reader)?;
        if !wal_before && wal_present(path) {
            logs::event("source.reread_after_wal");
            result = self.read_once(state, path, reader)?;
        }
        Ok(result)
    }

    fn read_once<T>(
        &self,
        state: &mut ReadState,
        path: &str,
        reader: &impl Fn(&Connection) -> Result<T, HistoryError>,
    ) -> Result<T, SourceError> {
        let key = if self.plain {
            None
        } else {
            Some(self.ensure_key(state)?)
        };
        // 接続は、この関数を出るときに drop されて閉じる
        let outcome = (self.open_db)(path, key.as_deref())
            .map_err(HistoryError::from)
            .and_then(|db| reader(&db));
        match outcome {
            Ok(result) => {
                state.not_a_db = 0;
                Ok(result)
            }
            Err(HistoryError::Schema(_)) => {
                logs::failure("source.schema", Some("SchemaError"));
                Err(SourceError {
                    reason: "schema_error",
                })
            }
            Err(HistoryError::Db(err)) => Err(self.classify(state, err.kind)),
        }
    }

    fn ensure_key(&self, state: &mut ReadState) -> Result<String, SourceError> {
        if let Some(key) = &state.key {
            return Ok(key.clone());
        }
        let verify = |key: &str| match self.db_path.as_deref() {
            Some(path) if !path.is_empty() => match verify_key(path, key) {
                VerifyKey::Ok => VerifyResult::Ok,
                VerifyKey::WrongKey => VerifyResult::WrongKey,
                VerifyKey::Unavailable => VerifyResult::Unavailable,
            },
            _ => VerifyResult::Unavailable,
        };
        let resolved = {
            let _flag = ResolvingFlag::raise(&self.key_resolving);
            self.resolver.try_resolve(&verify)
        };
        let resolved = match resolved {
            Ok(resolved) => resolved,
            Err(ResolveFailure::NotFound) => {
                return Err(SourceError {
                    reason: "key_unresolved",
                })
            }
            // 鍵とは関係なく DB を読めない。鍵の手入力へは誘導しない
            Err(ResolveFailure::Unavailable) => {
                return Err(SourceError {
                    reason: "db_unreadable",
                })
            }
        };
        state.key = Some(resolved.key.clone());
        lock(&self.status).key_source = Some(resolved.source);
        // 保存済みの鍵（cache）はもう保存されている。それ以外だけ保存する
        if resolved.source != KeySource::Cache && !self.key_store.save(&resolved.key) {
            logs::failure("source.key_save", None);
        }
        logs::event(&format!("source.key.{}", resolved.source.as_str()));
        Ok(resolved.key)
    }

    fn classify(&self, state: &mut ReadState, kind: DbErrorKind) -> SourceError {
        let code = match kind {
            DbErrorKind::NotADb => Some("SQLITE_NOTADB"),
            DbErrorKind::Busy => Some("SQLITE_BUSY"),
            DbErrorKind::Other => None,
        };
        logs::failure(
            &format!("source.read.{}", code.unwrap_or("-")),
            Some("DbError"),
        );
        match kind {
            DbErrorKind::NotADb => {
                state.not_a_db += 1;
                if state.not_a_db >= NOTADB_LIMIT {
                    // 鍵が変わったとみなして、次回は取得からやり直す
                    state.not_a_db = 0;
                    state.key = None;
                    lock(&self.status).key_source = None;
                    self.resolver.invalidate();
                }
                SourceError {
                    reason: "key_error",
                }
            }
            DbErrorKind::Busy => SourceError { reason: "busy" },
            DbErrorKind::Other => SourceError { reason: "io_error" },
        }
    }
}
