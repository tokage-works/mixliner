//! Serato DJ の再生履歴（master.sqlite の history_entry）の読み取り。
//!
//! 開いた読み取り専用の接続を受け取り、rekordbox（history.rs）と同じ形の履歴と曲を返す。
//! 書き込み系の SQL は使わない。1 回の呼び出しの読み取りは BEGIN ... COMMIT で囲む。
//! DB について確かめたことは docs/serato-history.md。
//!
//! **時刻は、再生を始めた時刻でなく、デッキに読み込んだ時刻**（音が出た時刻は履歴に残らない）。
//! そのまま開始時刻として扱い、PlayedTimeSource::SeratoLoad で見分ける。

use chrono::{DateTime, Utc};
use rusqlite::{params_from_iter, Connection};
use sha2::{Digest, Sha256};

use crate::history::{read_row, snapshot};
use crate::jscompat::py_strip;
use crate::model::{PlayedTime, PlayedTimeSource, PlayedTrack, Session};
use crate::rb::normalize::SqlValue;
use crate::rb::schema::{quote_ident, table_columns, HistoryError, SchemaError};
use crate::rewind::Play;
use crate::timing::to_local;

/// 読み込んでからこの秒数に満たないうちに、同じデッキで入れ替えた曲は出さない（選曲中の読み込み）
const MIN_LOADED_SECONDS: i64 = 20;
/// ID の先頭に付け、rekordbox の ID と混ざらないようにする
const ID_PREFIX: &str = "serato:";
const SPOTIFY_PREFIX: &str = "streaming://spotify/";
const REQUIRED_COLUMNS: [&str; 4] = ["id", "session_id", "start_time", "end_time"];

/// 履歴の時刻は読み込んだ時刻なので、ずらさない
pub const PLAYED_TIME: PlayedTime = PlayedTime {
    seconds: 0,
    source: PlayedTimeSource::SeratoLoad,
};

/// 実在する列名
struct Schema {
    entry: Vec<String>,
    session: Vec<String>,
    asset: Vec<String>,
}

fn has(columns: &[String], name: &str) -> bool {
    columns.iter().any(|column| column == name)
}

/// 列の式。無い列は NULL にする
fn column(alias: &str, columns: &[String], name: &str) -> String {
    if has(columns, name) {
        format!("{alias}.{}", quote_ident(name))
    } else {
        "NULL".to_string()
    }
}

fn inspect(db: &Connection) -> Result<Schema, HistoryError> {
    let schema = Schema {
        entry: table_columns(db, "history_entry")?,
        session: table_columns(db, "history_session")?,
        asset: table_columns(db, "asset")?,
    };
    if schema.entry.is_empty() {
        return Err(SchemaError {
            reason: "missing_table",
        }
        .into());
    }
    if !REQUIRED_COLUMNS.iter().all(|name| has(&schema.entry, name)) {
        return Err(SchemaError {
            reason: "missing_column",
        }
        .into());
    }
    Ok(schema)
}

/// 掛けた曲とみなす行の条件。まだ入れ替えていない行（end_time が -1 か NULL）は残す。
fn played_clause() -> String {
    let loaded = "COALESCE(h.end_time - h.start_time, -1)";
    format!("h.start_time > 0 AND ({loaded} < 0 OR {loaded} >= {MIN_LOADED_SECONDS})")
}

/// UTC の UNIX 秒
fn time_of(value: &SqlValue) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp(value.as_integer()?, 0)
}

/// 前後の空白を除いた文字列。無ければ空文字が入っているので、空は None にする
fn text_of(value: &SqlValue) -> Option<String> {
    let text = py_strip(value.as_text()?);
    (!text.is_empty()).then(|| text.to_string())
}

fn session_id_of(value: &SqlValue) -> Option<String> {
    let id = value.as_integer().filter(|id| *id >= 0)?;
    Some(format!("{ID_PREFIX}{id}"))
}

/// 曲の ID。asset の行は曲を消すと無くなるので、履歴に残る場所（portable_id）から作る。
/// 場所をそのまま書き出さないよう、ハッシュにする
fn content_id_of(portable_id: &SqlValue) -> Option<String> {
    let place = portable_id.as_text().filter(|text| !text.is_empty())?;
    let digest = Sha256::digest(place.as_bytes());
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    Some(format!("{ID_PREFIX}{hex}"))
}

fn spotify_id_of(portable_id: &SqlValue) -> Option<String> {
    let id = portable_id.as_text()?.strip_prefix(SPOTIFY_PREFIX)?;
    let valid = id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric());
    valid.then(|| id.to_string())
}

/// BPM。rekordbox と同じく小数 2 桁にする
fn bpm_of(value: &SqlValue) -> Option<f64> {
    let bpm = value.as_number().filter(|n| n.is_finite() && *n > 0.0)?;
    Some((bpm * 100.0).round() / 100.0)
}

/// 曲の長さ（秒。rekordbox と同じく整数にする）
fn length_of(ms: &SqlValue, seconds: &SqlValue) -> Option<f64> {
    ms.as_number()
        .map(|ms| ms / 1000.0)
        .filter(|n| *n > 0.0)
        .or_else(|| seconds.as_number())
        .map(f64::round)
        .filter(|n| n.is_finite() && *n > 0.0)
}

/// `2021` と `2023-06-18T12:00:00Z` の形がある。先頭の 4 桁を年とする
fn year_of(value: &SqlValue) -> Option<i64> {
    let text = value.as_text()?.get(..4)?;
    let digits = text.bytes().all(|b| b.is_ascii_digit());
    digits
        .then(|| text.parse().ok())
        .flatten()
        .filter(|y| *y > 0)
}

/// 0〜1 の実数を 0〜5 にする
fn rating_of(value: &SqlValue) -> Option<i64> {
    let rating = value.as_number().filter(|n| (0.0..=1.0).contains(n))?;
    Some((rating * 5.0).round() as i64)
}

/// 履歴の一覧。最後の曲が新しい順。
pub fn list_sessions(db: &Connection) -> Result<Vec<Session>, HistoryError> {
    let rows = snapshot(db, || {
        let schema = inspect(db)?;
        let (name, join) = if has(&schema.session, "id") {
            (
                column("s", &schema.session, "name"),
                "LEFT JOIN history_session AS s ON s.id = h.session_id",
            )
        } else {
            ("NULL".to_string(), "")
        };
        let sql = format!(
            "SELECT h.session_id, {name}, COUNT(*), MIN(h.start_time), MAX(h.start_time) \
             FROM history_entry AS h {join} WHERE {} \
             GROUP BY h.session_id ORDER BY MAX(h.start_time) DESC, h.session_id DESC",
            played_clause()
        );
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query([])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            found.push(read_row(row, 5)?);
        }
        Ok(found)
    })?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            Some(Session {
                history_id: session_id_of(&row[0]),
                name: text_of(&row[1]),
                track_count: usize::try_from(row[2].as_integer()?).ok()?,
                first_utc: time_of(&row[3])?,
                last_utc: time_of(&row[4])?,
            })
        })
        .collect())
}

/// すべての曲の、時刻と ID だけ。全期間を数えるために、曲の情報は読まない
pub fn list_plays(db: &Connection) -> Result<Vec<Play>, HistoryError> {
    snapshot(db, || {
        let schema = inspect(db)?;
        let sql = format!(
            "SELECT h.start_time, h.session_id, {} FROM history_entry AS h WHERE {} ORDER BY h.id",
            column("h", &schema.entry, "portable_id"),
            played_clause()
        );
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query([])?;
        let mut plays = Vec::new();
        while let Some(row) = rows.next()? {
            let values = read_row(row, 3)?;
            if let Some(created_at_utc) = time_of(&values[0]) {
                plays.push(Play {
                    created_at_utc,
                    history_id: session_id_of(&values[1]),
                    content_id: content_id_of(&values[2]),
                });
            }
        }
        Ok(plays)
    })
}

/// 1 つの履歴の曲（読み込んだ順）。history_id は list_sessions が返したもの。
/// zone は、曲を追加した日付を決める時刻帯。
pub fn list_tracks_in_session(
    db: &Connection,
    history_id: Option<&str>,
    zone: &str,
) -> Result<Vec<PlayedTrack>, HistoryError> {
    let Some(history_id) = history_id else {
        return query_tracks(db, "h.session_id < 0", &[], zone);
    };
    // rekordbox の履歴の ID などは、ここには無い
    let Some(id) = history_id
        .strip_prefix(ID_PREFIX)
        .and_then(|id| id.parse::<i64>().ok())
    else {
        return Ok(Vec::new());
    };
    query_tracks(db, "h.session_id = ?", &[id], zone)
}

/// 読み込んだ時刻が [from, to) の曲（読み込んだ順）。
pub fn list_tracks_in_range(
    db: &Connection,
    from_utc: DateTime<Utc>,
    to_utc: DateTime<Utc>,
    zone: &str,
) -> Result<Vec<PlayedTrack>, HistoryError> {
    let mut tracks = query_tracks(
        db,
        "h.start_time >= ? AND h.start_time <= ?",
        &[from_utc.timestamp(), to_utc.timestamp()],
        zone,
    )?;
    tracks.retain(|track| from_utc <= track.created_at_utc && track.created_at_utc < to_utc);
    Ok(tracks)
}

fn query_tracks(
    db: &Connection,
    condition: &str,
    params: &[i64],
    zone: &str,
) -> Result<Vec<PlayedTrack>, HistoryError> {
    snapshot(db, || {
        let schema = inspect(db)?;
        let linked = has(&schema.asset, "id") && has(&schema.entry, "asset_id");
        let entry = |name: &str| column("h", &schema.entry, name);
        let asset = |name: &str| {
            if linked {
                column("a", &schema.asset, name)
            } else {
                "NULL".to_string()
            }
        };
        let columns = [
            "h.id".to_string(),
            "h.session_id".to_string(),
            "h.start_time".to_string(),
            entry("portable_id"),
            entry("name"),
            entry("artist"),
            entry("album"),
            entry("genre"),
            entry("label"),
            entry("remixer"),
            entry("composer"),
            entry("comments"),
            // 解析の前に読み込んだ曲は、履歴の側が空のまま残る。今の曲の値で補う
            format!("COALESCE({}, {})", entry("bpm"), asset("bpm")),
            format!("COALESCE(NULLIF({}, ''), {})", entry("key"), asset("key")),
            entry("length_ms"),
            entry("length_sec"),
            entry("year"),
            entry("rating"),
            entry("time_added"),
            asset("dj_play_count"),
        ];
        let join = if linked {
            "LEFT JOIN asset AS a ON a.id = h.asset_id"
        } else {
            ""
        };
        let sql = format!(
            "SELECT {} FROM history_entry AS h {join} WHERE {} AND {condition} \
             ORDER BY h.start_time, h.id",
            columns.join(", "),
            played_clause()
        );
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(params))?;
        let mut tracks = Vec::new();
        while let Some(row) = rows.next()? {
            tracks.extend(track_of(&read_row(row, columns.len())?, zone));
        }
        Ok(tracks)
    })
}

/// query_tracks の 1 行
fn track_of(row: &[SqlValue], zone: &str) -> Option<PlayedTrack> {
    let id = row[0].as_integer()?;
    let mut track = PlayedTrack::minimal(&format!("{ID_PREFIX}{id}"), time_of(&row[2])?);
    track.rowid = id;
    track.history_id = session_id_of(&row[1]);
    track.content_id = content_id_of(&row[3]);
    track.spotify_track_id = spotify_id_of(&row[3]);
    track.title = text_of(&row[4]);
    track.artist = text_of(&row[5]);
    track.album = text_of(&row[6]);
    track.genre = text_of(&row[7]);
    track.label = text_of(&row[8]);
    track.remixer = text_of(&row[9]);
    track.composer = text_of(&row[10]);
    track.comment = text_of(&row[11]);
    track.bpm = bpm_of(&row[12]);
    track.key = text_of(&row[13]);
    track.length_seconds = length_of(&row[14], &row[15]);
    track.length_is_integer = track.length_seconds.is_some();
    track.release_year = year_of(&row[16]);
    track.rating = rating_of(&row[17]);
    track.date_added = time_of(&row[18])
        .filter(|at| at.timestamp() > 0)
        .map(|at| to_local(at, zone).format("%Y-%m-%d").to_string());
    track.play_count = row[19].as_integer().filter(|count| *count >= 0);
    Some(track)
}
