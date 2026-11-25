//! DB のスキーマの確認。

use std::collections::HashMap;
use std::fmt;
use std::sync::OnceLock;

use regex::Regex;
use rusqlite::types::ValueRef;
use rusqlite::Connection;

use crate::jscompat::JS_S_CLASS;
use crate::rb::db::DbError;

/// 名前表（テーブル名、名前列）
pub const NAME_TABLES: [(&str, &str); 5] = [
    ("djmdArtist", "Name"),
    ("djmdAlbum", "Name"),
    ("djmdKey", "ScaleName"),
    ("djmdGenre", "Name"),
    ("djmdLabel", "Name"),
];

/// 名前表の名前列。名前表でなければ None
pub fn name_column(table: &str) -> Option<&'static str> {
    NAME_TABLES
        .iter()
        .find(|(name, _)| *name == table)
        .map(|(_, column)| *column)
}

/// 必須のテーブルや列がない。reason は missing_table / missing_column / without_rowid。
#[derive(Debug)]
pub struct SchemaError {
    pub reason: &'static str,
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.reason)
    }
}

impl std::error::Error for SchemaError {}

/// 履歴を読むときのエラー。スキーマの不備か、DB の読み取りの失敗（種類だけ）。
///
/// history.rs からも `pub use` で見える。schema.rs に置くのは、循環を避けるため。
#[derive(Debug)]
pub enum HistoryError {
    Schema(SchemaError),
    Db(DbError),
}

impl fmt::Display for HistoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HistoryError::Schema(err) => err.fmt(f),
            HistoryError::Db(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for HistoryError {}

impl From<SchemaError> for HistoryError {
    fn from(err: SchemaError) -> Self {
        HistoryError::Schema(err)
    }
}

impl From<DbError> for HistoryError {
    fn from(err: DbError) -> Self {
        HistoryError::Db(err)
    }
}

impl From<rusqlite::Error> for HistoryError {
    fn from(err: rusqlite::Error) -> Self {
        HistoryError::Db(DbError::from_sqlite(&err))
    }
}

/// テーブル名 -> 実在する列名。存在しないテーブルはキーなし。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchemaInfo {
    pub tables: HashMap<String, Vec<String>>,
}

impl SchemaInfo {
    /// 表の列名。表がなければ None
    pub fn get(&self, table: &str) -> Option<&[String]> {
        self.tables.get(table).map(Vec::as_slice)
    }
}

/// 識別子のクォート（許可リストまたは table_info 由来の名前にのみ使う）。
pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// DB の文字列を Python の `errors="replace"` と同じように読む
pub fn lossy(value: ValueRef<'_>) -> Option<String> {
    match value {
        ValueRef::Text(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    }
}

fn without_rowid_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // 固定の正規表現なので、コンパイルは失敗しない
    RE.get_or_init(|| {
        Regex::new(&format!("(?i)WITHOUT[{JS_S_CLASS}]+ROWID")).expect("固定の正規表現")
    })
}

/// 表の列名を読む（PRAGMA table_info の 2 番目の列）。表がなければ空。
pub fn table_columns(db: &Connection, table: &str) -> Result<Vec<String>, rusqlite::Error> {
    let mut stmt = db.prepare(&format!("PRAGMA table_info({})", quote_ident(table)))?;
    let mut rows = stmt.query([])?;
    let mut names = Vec::new();
    while let Some(row) = rows.next()? {
        names.push(lossy(row.get_ref(1)?).unwrap_or_default());
    }
    Ok(names)
}

/// 必要な表と列を確かめて、実在する列名を返す。
pub fn inspect_schema(db: &Connection) -> Result<SchemaInfo, HistoryError> {
    let mut by_name: HashMap<String, String> = HashMap::new();
    {
        let mut stmt = db.prepare("SELECT name, sql FROM sqlite_master WHERE type = 'table'")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let name = lossy(row.get_ref(0)?).unwrap_or_default();
            let sql = lossy(row.get_ref(1)?).unwrap_or_default();
            by_name.insert(name, sql);
        }
    }
    let mut info = SchemaInfo::default();
    // djmdHistory（履歴プレイリスト）は任意。なければセッションの名前を出さない
    let known = ["djmdSongHistory", "djmdContent", "djmdHistory"]
        .into_iter()
        .chain(NAME_TABLES.iter().map(|(name, _)| *name));
    for table in known {
        if !by_name.contains_key(table) {
            continue;
        }
        info.tables
            .insert(table.to_string(), table_columns(db, table)?);
    }
    let (Some(history), Some(content)) = (info.get("djmdSongHistory"), info.get("djmdContent"))
    else {
        return Err(SchemaError {
            reason: "missing_table",
        }
        .into());
    };
    let has = |cols: &[String], name: &str| cols.iter().any(|col| col == name);
    if !has(history, "ID") || !has(history, "ContentID") || !has(content, "ID") {
        return Err(SchemaError {
            reason: "missing_column",
        }
        .into());
    }
    let song_history_sql = by_name.get("djmdSongHistory").map_or("", String::as_str);
    if without_rowid_regex().is_match(song_history_sql) {
        return Err(SchemaError {
            reason: "without_rowid",
        }
        .into());
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_ident_doubles_quotes() {
        assert_eq!(quote_ident("ID"), "\"ID\"");
        assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
    }

    #[test]
    fn name_columns() {
        assert_eq!(name_column("djmdKey"), Some("ScaleName"));
        assert_eq!(name_column("djmdArtist"), Some("Name"));
        assert_eq!(name_column("djmdContent"), None);
    }

    #[test]
    fn without_rowid_pattern() {
        // Python: re.compile(rf"WITHOUT[{JS_S}]+ROWID", re.IGNORECASE | re.ASCII)
        let re = without_rowid_regex();
        assert!(re.is_match("x (a)) WITHOUT ROWID"));
        assert!(re.is_match("x (a)) without\u{3000}rowid"));
        assert!(re.is_match("x (a)) Without\t\n ROWID"));
        assert!(!re.is_match("x (a))"));
        assert!(!re.is_match("WITHOUTROWID"));
    }
}
