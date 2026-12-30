//! 再生履歴（djmdSongHistory）の読み取り。
//!
//! 開いた読み取り専用の接続を受け取り、セッション（HistoryID ごとのまとまり）と
//! 曲の一覧を返す。書き込み系の SQL は使わない。
//! 1 回の呼び出しの読み取りは BEGIN ... COMMIT で囲み、WAL の同じ時点を見る。

use std::collections::{BTreeSet, HashMap, HashSet};

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{params_from_iter, Connection};

use crate::jscompat::py_strip;
use crate::model::{clean_date, normalize_rating, PlayedTrack, Session};
use crate::rb::normalize::{build_track, text_or_null, ContentValues, SqlValue, TrackSource};
use crate::rb::schema::{inspect_schema, name_column, quote_ident, table_columns, SchemaInfo};
use crate::rewind::Play;
use crate::timing::parse_created_at;

pub use crate::rb::schema::{HistoryError, SchemaError};

/// 曲の項目、参照する djmdContent の列、名前表
const NAME_JOINS: [(&str, &str, &str); 8] = [
    ("artist", "ArtistID", "djmdArtist"),
    ("album", "AlbumID", "djmdAlbum"),
    ("key", "KeyID", "djmdKey"),
    ("genre", "GenreID", "djmdGenre"),
    ("label", "LabelID", "djmdLabel"),
    ("remixer", "RemixerID", "djmdArtist"),
    ("composer", "ComposerID", "djmdArtist"),
    ("original_artist", "OrgArtistID", "djmdArtist"),
];
const CONTENT_COLUMNS: [&str; 10] = [
    "Title",
    "BPM",
    "Length",
    "FolderPath",
    "ImagePath",
    "Rating",
    "Commnt",
    "ReleaseYear",
    "DJPlayCount",
    "StockDate",
];
/// IN (?, ?, ...) に渡すパラメータの 1 回あたりの最大数（SQLite の上限対策）
const IN_CHUNK: usize = 500;
/// djmdHistory をたどる親の最大の深さ
const MAX_DEPTH: usize = 16;

/// 読み取り専用のトランザクション。エラーのときも必ず終わらせる。
pub(crate) fn snapshot<T>(
    db: &Connection,
    body: impl FnOnce() -> Result<T, HistoryError>,
) -> Result<T, HistoryError> {
    db.execute_batch("BEGIN")?;
    let result = body();
    let commit = db.execute_batch("COMMIT");
    match (result, commit) {
        (Err(err), _) => Err(err),
        (Ok(_), Err(err)) => Err(err.into()),
        (Ok(value), Ok(())) => Ok(value),
    }
}

/// djmdSongHistory の列名
fn history_columns(info: &SchemaInfo) -> &[String] {
    info.get("djmdSongHistory").unwrap_or(&[])
}

fn has_column(columns: &[String], name: &str) -> bool {
    columns.iter().any(|column| column == name)
}

/// 削除された行を除く条件（列がなければ条件なし）。
fn live_clause(info: &SchemaInfo) -> &'static str {
    if has_column(history_columns(info), "rb_local_deleted") {
        "COALESCE(h.rb_local_deleted, 0) <> 1"
    } else {
        "1 = 1"
    }
}

/// 1 行ぶんの値を SqlValue にして読む
pub(crate) fn read_row(
    row: &rusqlite::Row<'_>,
    count: usize,
) -> Result<Vec<SqlValue>, rusqlite::Error> {
    (0..count)
        .map(|i| row.get_ref(i).map(SqlValue::from_ref))
        .collect()
}

/// HistoryID -> 親を辿った名前。djmdHistory が使えなければ空。
fn session_names(
    db: &Connection,
    info: &SchemaInfo,
) -> Result<HashMap<String, String>, HistoryError> {
    let Some(cols) = info.get("djmdHistory") else {
        return Ok(HashMap::new());
    };
    if !has_column(cols, "ID") || !has_column(cols, "Name") {
        return Ok(HashMap::new());
    }
    let parent_sql = if has_column(cols, "ParentID") {
        quote_ident("ParentID")
    } else {
        "NULL".into()
    };
    let sql = format!(
        "SELECT {}, {}, {} FROM {}",
        quote_ident("ID"),
        quote_ident("Name"),
        parent_sql,
        quote_ident("djmdHistory")
    );
    // ID -> (自分の名前, 親の ID)
    let mut nodes: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    let mut stmt = db.prepare(&sql)?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let values = read_row(row, 3)?;
        if let Some(key) = text_or_null(&values[0]) {
            nodes.insert(key, (text_or_null(&values[1]), text_or_null(&values[2])));
        }
    }
    let mut result = HashMap::new();
    for (key, (own, parent)) in &nodes {
        let Some(own) = own else {
            continue;
        };
        let mut parts = vec![own.clone()];
        let mut seen: HashSet<&str> = HashSet::from([key.as_str()]);
        let mut current = parent.as_deref();
        for _ in 0..MAX_DEPTH {
            let Some(id) = current else {
                break;
            };
            if id == "root" || seen.contains(id) {
                break;
            }
            // 親が見つからなければ、そこで止める
            let Some((name, next)) = nodes.get(id) else {
                break;
            };
            seen.insert(id);
            if let Some(name) = name {
                parts.push(name.clone());
            }
            current = next.as_deref();
        }
        parts.reverse();
        result.insert(key.clone(), parts.join("/"));
    }
    Ok(result)
}

/// ContentID -> マイタグ名（グループの Seq、タグの Seq、名前の順）。表や列がなければ空。
fn read_my_tags(
    db: &Connection,
    content_ids: &[String],
) -> Result<HashMap<String, Vec<String>>, HistoryError> {
    if content_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let tag_cols = table_columns(db, "djmdMyTag")?;
    let song_cols = table_columns(db, "djmdSongMyTag")?;
    if !["ID", "Name", "Seq", "ParentID"]
        .iter()
        .all(|name| has_column(&tag_cols, name))
    {
        return Ok(HashMap::new());
    }
    if !["MyTagID", "ContentID"]
        .iter()
        .all(|name| has_column(&song_cols, name))
    {
        return Ok(HashMap::new());
    }
    let mut conditions: Vec<String> = Vec::new();
    if has_column(&song_cols, "rb_local_deleted") {
        conditions.push("COALESCE(s.rb_local_deleted, 0) <> 1".to_string());
    }
    if has_column(&tag_cols, "rb_local_deleted") {
        conditions.push("COALESCE(t.rb_local_deleted, 0) <> 1".to_string());
    }
    let q = quote_ident;
    let mut result: HashMap<String, Vec<String>> = HashMap::new();
    for chunk in content_ids.chunks(IN_CHUNK) {
        let marks = vec!["?"; chunk.len()].join(",");
        let mut wheres = vec![format!("s.{} IN ({marks})", q("ContentID"))];
        wheres.extend(conditions.iter().cloned());
        let sql = format!(
            "SELECT s.{} , t.{} FROM {} AS s JOIN {} AS t ON t.{} = s.{} \
             LEFT JOIN {} AS p ON p.{} = t.{} WHERE {} \
             ORDER BY COALESCE(p.{}, 0), t.{}, t.{}",
            q("ContentID"),
            q("Name"),
            q("djmdSongMyTag"),
            q("djmdMyTag"),
            q("ID"),
            q("MyTagID"),
            q("djmdMyTag"),
            q("ID"),
            q("ParentID"),
            wheres.join(" AND "),
            q("Seq"),
            q("Seq"),
            q("Name"),
        );
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(chunk.iter()))?;
        while let Some(row) = rows.next()? {
            let values = read_row(row, 2)?;
            let (Some(key), Some(tag)) = (text_or_null(&values[0]), text_or_null(&values[1]))
            else {
                continue;
            };
            if py_strip(&tag).is_empty() {
                continue;
            }
            let names = result.entry(key).or_default();
            if !names.contains(&tag) {
                names.push(tag);
            }
        }
    }
    Ok(result)
}

/// 前後の空白を除く。空になれば None。改行は残す。
fn comment(value: &SqlValue) -> Option<String> {
    let text = text_or_null(value)?;
    let stripped = py_strip(&text);
    if stripped.is_empty() {
        None
    } else {
        Some(stripped.to_string())
    }
}

fn release_year(value: &SqlValue) -> Option<i64> {
    value.as_integer().filter(|year| (1..=9999).contains(year))
}

fn play_count(value: &SqlValue) -> Option<i64> {
    value.as_integer().filter(|count| *count >= 0)
}

/// 評価。数値だけを受ける（文字列や BLOB は None）
fn rating(value: &SqlValue) -> Option<i64> {
    value.as_number().and_then(normalize_rating)
}

/// セッション一覧。最後の再生が新しい順。
pub fn list_sessions(db: &Connection) -> Result<Vec<Session>, HistoryError> {
    let loaded = snapshot(db, || {
        let info = inspect_schema(db)?;
        let cols = history_columns(&info);
        if !has_column(cols, "created_at") {
            return Ok(None);
        }
        let group = if has_column(cols, "HistoryID") {
            quote_ident("HistoryID")
        } else {
            "NULL".into()
        };
        let sql = format!(
            "SELECT {group}, h.created_at FROM {} AS h WHERE {}",
            quote_ident("djmdSongHistory"),
            live_clause(&info)
        );
        let mut pairs: Vec<(SqlValue, SqlValue)> = Vec::new();
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let mut values = read_row(row, 2)?;
            let created_at = values.remove(1);
            pairs.push((values.remove(0), created_at));
        }
        drop(rows);
        drop(stmt);
        let names = session_names(db, &info)?;
        Ok(Some((pairs, names)))
    })?;
    let Some((rows, names)) = loaded else {
        return Ok(Vec::new());
    };
    // HistoryID ごとの時刻。出てきた順を保つ（同時刻の並びを Python 版と同じにするため）
    let mut order: Vec<Option<String>> = Vec::new();
    let mut groups: HashMap<Option<String>, Vec<DateTime<Utc>>> = HashMap::new();
    for (history_id, created_at) in &rows {
        let Some(parsed) = created_at.as_text().and_then(parse_created_at) else {
            continue;
        };
        let key = text_or_null(history_id);
        groups
            .entry(key.clone())
            .or_insert_with(|| {
                order.push(key);
                Vec::new()
            })
            .push(parsed);
    }
    let mut sessions: Vec<Session> = Vec::with_capacity(order.len());
    for key in order {
        let times = &groups[&key];
        let (Some(first), Some(last)) = (times.iter().min(), times.iter().max()) else {
            continue;
        };
        sessions.push(Session {
            name: key.as_ref().and_then(|id| names.get(id).cloned()),
            history_id: key,
            track_count: times.len(),
            first_utc: *first,
            last_utc: *last,
        });
    }
    // 安定ソート。同時刻は出てきた順のまま
    sessions.sort_by_key(|session| std::cmp::Reverse(session.last_utc));
    Ok(sessions)
}

/// すべての記録の、時刻と ID だけ（DB の順のまま）。全期間を数えるために、曲の情報は読まない
pub fn list_plays(db: &Connection) -> Result<Vec<Play>, HistoryError> {
    snapshot(db, || {
        let info = inspect_schema(db)?;
        let cols = history_columns(&info);
        if !has_column(cols, "created_at") {
            return Ok(Vec::new());
        }
        let column = |name: &str| {
            if has_column(cols, name) {
                format!("h.{}", quote_ident(name))
            } else {
                "NULL".to_string()
            }
        };
        let sql = format!(
            "SELECT h.created_at, {}, {} FROM {} AS h WHERE {}",
            column("HistoryID"),
            column("ContentID"),
            quote_ident("djmdSongHistory"),
            live_clause(&info)
        );
        let mut plays = Vec::new();
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let values = read_row(row, 3)?;
            let Some(created_at_utc) = values[0].as_text().and_then(parse_created_at) else {
                continue;
            };
            plays.push(Play {
                created_at_utc,
                history_id: text_or_null(&values[1]),
                content_id: text_or_null(&values[2]),
            });
        }
        Ok(plays)
    })
}

/// JOIN 1 回で曲を読み、created_at と rowid の順に並べる。マイタグは読まない（attach_my_tags）。
fn query_tracks(
    db: &Connection,
    info: &SchemaInfo,
    extra_where: &str,
    params: &[String],
) -> Result<Vec<PlayedTrack>, HistoryError> {
    let history_cols = history_columns(info);
    let content_cols = info.get("djmdContent").unwrap_or(&[]);
    if !has_column(history_cols, "created_at") {
        return Ok(Vec::new());
    }

    let mut select: Vec<(&str, String)> = vec![("rowid", "h.rowid".to_string())];
    for column in ["ID", "HistoryID", "TrackNo", "created_at", "ContentID"] {
        let expr = if has_column(history_cols, column) {
            format!("h.{}", quote_ident(column))
        } else {
            "NULL".to_string()
        };
        select.push((column, expr));
    }
    select.push(("_content_id", "c.ID".to_string()));
    for column in CONTENT_COLUMNS {
        let expr = if has_column(content_cols, column) {
            format!("c.{}", quote_ident(column))
        } else {
            "NULL".to_string()
        };
        select.push((column, expr));
    }
    let mut joins = String::new();
    for (index, (field, fk_column, table)) in NAME_JOINS.iter().enumerate() {
        let alias = format!("n{index}");
        let table_cols = info.get(table).unwrap_or(&[]);
        let column = name_column(table).unwrap_or("Name");
        if has_column(table_cols, "ID")
            && has_column(table_cols, column)
            && has_column(content_cols, fk_column)
        {
            joins.push_str(&format!(
                " LEFT JOIN {} AS {alias} ON {alias}.{} = c.{}",
                quote_ident(table),
                quote_ident("ID"),
                quote_ident(fk_column)
            ));
            select.push((field, format!("{alias}.{}", quote_ident(column))));
        } else {
            select.push((field, "NULL".to_string()));
        }
    }

    let exprs: Vec<&str> = select.iter().map(|(_, expr)| expr.as_str()).collect();
    let sql = format!(
        "SELECT {} FROM {} AS h LEFT JOIN {} AS c ON c.{} = h.{}{joins} WHERE {}{extra_where}",
        exprs.join(", "),
        quote_ident("djmdSongHistory"),
        quote_ident("djmdContent"),
        quote_ident("ID"),
        quote_ident("ContentID"),
        live_clause(info),
    );
    let index_of: HashMap<&str, usize> = select
        .iter()
        .enumerate()
        .map(|(i, (name, _))| (*name, i))
        .collect();
    let at = |values: &[SqlValue], name: &str| -> SqlValue {
        index_of
            .get(name)
            .and_then(|i| values.get(*i))
            .cloned()
            .unwrap_or(SqlValue::Null)
    };

    let mut parsed_rows: Vec<(DateTime<Utc>, i64, PlayedTrack)> = Vec::new();
    let mut stmt = db.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(params.iter()))?;
    while let Some(row) = rows.next()? {
        let values = read_row(row, select.len())?;
        let created_at = at(&values, "created_at");
        let Some(created) = created_at.as_text().and_then(parse_created_at) else {
            continue;
        };
        let rowid = at(&values, "rowid").as_integer().unwrap_or(0);
        let entry_id = text_or_null(&at(&values, "ID")).unwrap_or_default();
        let content_id = text_or_null(&at(&values, "ContentID"));
        let content = if at(&values, "_content_id") == SqlValue::Null {
            None
        } else {
            Some(ContentValues {
                title: at(&values, "Title"),
                bpm: at(&values, "BPM"),
                length: at(&values, "Length"),
                folder_path: at(&values, "FolderPath"),
                release_date: SqlValue::Null,
            })
        };
        let built = build_track(&TrackSource {
            rowid,
            entry_id: entry_id.clone(),
            content_id: content_id.clone(),
            content,
            created_at,
            artist: at(&values, "artist"),
            album: at(&values, "album"),
            key: at(&values, "key"),
            genre: at(&values, "genre"),
            label: at(&values, "label"),
        });
        let image_path = match at(&values, "ImagePath") {
            SqlValue::Text(text) if !text.is_empty() => Some(text),
            _ => None,
        };
        parsed_rows.push((
            created,
            rowid,
            PlayedTrack {
                song_history_id: entry_id,
                rowid,
                history_id: text_or_null(&at(&values, "HistoryID")),
                track_no: at(&values, "TrackNo").as_integer(),
                content_id,
                created_at_utc: created,
                title: built.title,
                artist: built.artist,
                album: built.album,
                genre: built.genre,
                label: built.label,
                key: built.key,
                bpm: built.bpm,
                length_seconds: built.length_seconds,
                length_is_integer: built.length_is_integer,
                spotify_track_id: built.spotify_track_id,
                encrypted_fields: built.encrypted_fields,
                image_path,
                rating: rating(&at(&values, "Rating")),
                comment: comment(&at(&values, "Commnt")),
                release_year: release_year(&at(&values, "ReleaseYear")),
                play_count: play_count(&at(&values, "DJPlayCount")),
                date_added: text_or_null(&at(&values, "StockDate"))
                    .as_deref()
                    .and_then(clean_date),
                remixer: text_or_null(&at(&values, "remixer")),
                composer: text_or_null(&at(&values, "composer")),
                original_artist: text_or_null(&at(&values, "original_artist")),
                my_tags: Vec::new(),
            },
        ));
    }
    drop(rows);
    drop(stmt);
    parsed_rows.sort_by_key(|(created, rowid, _)| (*created, *rowid));
    Ok(parsed_rows.into_iter().map(|(_, _, track)| track).collect())
}

/// 曲にマイタグを付ける。
fn attach_my_tags(
    db: &Connection,
    mut tracks: Vec<PlayedTrack>,
) -> Result<Vec<PlayedTrack>, HistoryError> {
    let content_ids: Vec<String> = tracks
        .iter()
        .filter_map(|track| track.content_id.clone())
        .collect::<BTreeSet<String>>()
        .into_iter()
        .collect();
    let mut my_tags = read_my_tags(db, &content_ids)?;
    for track in &mut tracks {
        if let Some(names) = track.content_id.as_ref().and_then(|id| my_tags.get_mut(id)) {
            track.my_tags = names.clone();
        }
    }
    Ok(tracks)
}

/// セッションの曲。history_id が None なら HistoryID のない行。再生順。
pub fn list_tracks_in_session(
    db: &Connection,
    history_id: Option<&str>,
) -> Result<Vec<PlayedTrack>, HistoryError> {
    snapshot(db, || {
        let info = inspect_schema(db)?;
        let column = format!("h.{}", quote_ident("HistoryID"));
        let has_history_id = has_column(history_columns(&info), "HistoryID");
        let tracks = match history_id {
            None if !has_history_id => query_tracks(db, &info, "", &[])?,
            Some(_) if !has_history_id => return Ok(Vec::new()),
            None => query_tracks(
                db,
                &info,
                &format!(" AND ({column} IS NULL OR {column} = '')"),
                &[],
            )?,
            Some(id) => query_tracks(db, &info, &format!(" AND {column} = ?"), &[id.to_string()])?,
        };
        attach_my_tags(db, tracks)
    })
}

/// created_at が [from_utc, to_utc) の曲。再生順。
pub fn list_tracks_in_range(
    db: &Connection,
    from_utc: DateTime<Utc>,
    to_utc: DateTime<Utc>,
) -> Result<Vec<PlayedTrack>, HistoryError> {
    snapshot(db, || {
        let tracks = tracks_in_range(db, from_utc, to_utc)?;
        attach_my_tags(db, tracks)
    })
}

/// list_tracks_in_range と同じ曲を、マイタグを読まずに返す（my_tags は空）。集計のように曲の数だけを使うとき用
pub fn list_plays_in_range(
    db: &Connection,
    from_utc: DateTime<Utc>,
    to_utc: DateTime<Utc>,
) -> Result<Vec<PlayedTrack>, HistoryError> {
    snapshot(db, || tracks_in_range(db, from_utc, to_utc))
}

fn tracks_in_range(
    db: &Connection,
    from_utc: DateTime<Utc>,
    to_utc: DateTime<Utc>,
) -> Result<Vec<PlayedTrack>, HistoryError> {
    // 文字列比較は日付部分だけを前後 1 日広げて粗く絞り、厳密な判定は日時で行う
    let day = TimeDelta::days(1);
    let low = from_utc
        .checked_sub_signed(day)
        .unwrap_or(from_utc)
        .format("%Y-%m-%d")
        .to_string();
    let high = to_utc
        .checked_add_signed(day)
        .unwrap_or(to_utc)
        .format("%Y-%m-%d")
        .to_string();
    let info = inspect_schema(db)?;
    if !has_column(history_columns(&info), "created_at") {
        return Ok(Vec::new());
    }
    let date_part = format!("substr(h.{}, 1, 10)", quote_ident("created_at"));
    let tracks = query_tracks(
        db,
        &info,
        &format!(" AND {date_part} >= ? AND {date_part} <= ?"),
        &[low, high],
    )?;
    Ok(tracks
        .into_iter()
        .filter(|track| from_utc <= track.created_at_utc && track.created_at_utc < to_utc)
        .collect())
}
