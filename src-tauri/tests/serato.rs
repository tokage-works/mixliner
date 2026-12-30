//! serato.rs の試験。架空の DB だけを使う。

use chrono::{DateTime, Utc};
use mixliner_lib::model::PlayedTrack;
use mixliner_lib::rb::schema::{HistoryError, SchemaError};
use mixliner_lib::serato::{
    list_plays, list_sessions, list_tracks_in_range, list_tracks_in_session,
};
use rusqlite::Connection;

const ZONE: &str = "Asia/Tokyo";
/// 2026-11-01 12:00:00 UTC
const T0: i64 = 1_793_534_400;

const TABLES: &str = "
CREATE TABLE history_session (id INTEGER PRIMARY KEY, start_time INTEGER, end_time INTEGER, name TEXT);
CREATE TABLE history_entry (id INTEGER PRIMARY KEY, portable_id TEXT, name TEXT, artist TEXT,
  album TEXT, genre TEXT, label TEXT, remixer TEXT, composer TEXT, comments TEXT, bpm REAL, key TEXT,
  length_ms INTEGER, length_sec INTEGER, year TEXT, rating REAL, time_added INTEGER,
  session_id INTEGER, asset_id INTEGER, start_time INTEGER, end_time INTEGER, played INTEGER);
CREATE TABLE asset (id INTEGER PRIMARY KEY, bpm REAL, key TEXT, dj_play_count INTEGER);
";

fn db(rows: &str) -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(TABLES).unwrap();
    db.execute_batch(rows).unwrap();
    db
}

/// id、履歴、読み込んだ時刻、入れ替えた時刻だけの行
fn entry(id: i64, session: i64, start: i64, end: &str) -> String {
    format!(
        "INSERT INTO history_entry (id, portable_id, name, session_id, start_time, end_time) \
         VALUES ({id}, 'music/{id}.mp3', '曲{id}', {session}, {start}, {end});"
    )
}

fn ids(tracks: &[PlayedTrack]) -> Vec<&str> {
    tracks.iter().map(|t| t.song_history_id.as_str()).collect()
}

fn at(seconds: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(seconds, 0).unwrap()
}

#[test]
fn short_loads_are_left_out_everywhere() {
    let rows = [
        entry(1, 1, T0, &(T0 + 300).to_string()),
        // 19 秒で入れ替えた曲は出さず、20 秒なら出す
        entry(2, 1, T0 + 200, &(T0 + 219).to_string()),
        entry(3, 1, T0 + 219, &(T0 + 239).to_string()),
        // まだ入れ替えていない（異常終了でも残りうる）
        entry(4, 1, T0 + 400, "-1"),
        entry(5, 1, T0 + 500, "NULL"),
        // 時計が戻った
        entry(6, 1, T0 + 600, &(T0 + 590).to_string()),
    ]
    .concat();
    let db = db(&rows);
    let wanted = ["serato:1", "serato:3", "serato:4", "serato:5", "serato:6"];
    let tracks = list_tracks_in_session(&db, Some("serato:1"), ZONE).unwrap();
    assert_eq!(ids(&tracks), wanted);
    let sessions = list_sessions(&db).unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].track_count, wanted.len());
    assert_eq!(sessions[0].first_utc, at(T0));
    assert_eq!(sessions[0].last_utc, at(T0 + 600));
    assert_eq!(list_plays(&db).unwrap().len(), wanted.len());
}

#[test]
fn sessions_are_newest_first_with_names() {
    let rows = [
        "INSERT INTO history_session VALUES (1, 0, 0, '2026/11/01'), (2, 0, -1, ''), (3, 0, 0, '空');"
            .to_string(),
        entry(1, 1, T0, "-1"),
        entry(2, 2, T0 + 90_000, "-1"),
        // 選曲の読み込みだけの履歴は出さない
        entry(3, 3, T0 + 99_000, &(T0 + 99_002).to_string()),
        // 履歴の行が無い
        entry(4, -1, T0 - 50, "-1"),
    ]
    .concat();
    let db = db(&rows);
    let sessions = list_sessions(&db).unwrap();
    let found: Vec<_> = sessions
        .iter()
        .map(|s| (s.history_id.as_deref(), s.name.as_deref()))
        .collect();
    assert_eq!(
        found,
        [
            (Some("serato:2"), None),
            (Some("serato:1"), Some("2026/11/01")),
            (None, None)
        ]
    );
    let orphan = list_tracks_in_session(&db, None, ZONE).unwrap();
    assert_eq!(ids(&orphan), ["serato:4"]);
    // rekordbox の ID では何も返さない
    for other in ["1", "h-1031", "serato:", "serato:x"] {
        let tracks = list_tracks_in_session(&db, Some(other), ZONE).unwrap();
        assert!(tracks.is_empty(), "{other}");
    }
}

#[test]
fn range_is_half_open_and_in_load_order() {
    let rows = [
        entry(1, 1, T0 + 100, "-1"),
        entry(2, 1, T0, "-1"),
        entry(3, 1, T0 + 200, "-1"),
    ]
    .concat();
    let db = db(&rows);
    let tracks = list_tracks_in_range(&db, at(T0), at(T0 + 200), ZONE).unwrap();
    assert_eq!(ids(&tracks), ["serato:2", "serato:1"]);
}

#[test]
fn values_are_cleaned_and_filled_from_asset() {
    let spotify = "7gDB5zDY7IxNmRfrJ9KR8J";
    let rows = format!(
        "INSERT INTO asset VALUES (7, 127.996, 'C#m', 3);
INSERT INTO history_entry VALUES (1, 'streaming://spotify/{spotify}', ' 曲 ', '人', '', 'House', '', '', '', 'a\nb ',
  NULL, '', 245600, NULL, '2023-06-18T12:00:00Z', 0.8, {added}, 1, 7, {T0}, -1, 1);
INSERT INTO history_entry VALUES (2, 'music/a.mp3', '曲2', '', '', '', '', '', '', '',
  128.0, '8A', NULL, 200, '2021', NULL, 0, 1, NULL, {second}, -1, 1);
INSERT INTO history_entry VALUES (3, 'streaming://spotify/short', '曲3', '', '', '', '', '', '', '',
  0, 'Ebm', 0, 0, '不明', NULL, NULL, 1, 99, {third}, -1, 1);",
        // 2026-10-31 20:00 UTC は日本時間の 11 月 1 日
        added = T0 - 16 * 3600,
        second = T0 + 300,
        third = T0 + 600,
    );
    let db = db(&rows);
    let tracks = list_tracks_in_session(&db, Some("serato:1"), ZONE).unwrap();
    let first = &tracks[0];
    assert_eq!(first.title.as_deref(), Some("曲"));
    assert_eq!(first.artist.as_deref(), Some("人"));
    assert_eq!(first.album, None);
    assert_eq!(first.comment.as_deref(), Some("a\nb"));
    assert_eq!(first.bpm, Some(128.0));
    assert_eq!(first.key.as_deref(), Some("C#m"));
    assert_eq!(first.length_seconds, Some(246.0));
    assert!(first.length_is_integer);
    assert_eq!(first.release_year, Some(2023));
    assert_eq!(first.rating, Some(4));
    assert_eq!(first.date_added.as_deref(), Some("2026-11-01"));
    assert_eq!(first.play_count, Some(3));
    assert_eq!(first.spotify_track_id.as_deref(), Some(spotify));
    assert_eq!(first.image_path, None);

    // 消した曲（asset_id が NULL）でも、履歴に残った値で出す
    let second = &tracks[1];
    assert_eq!(second.bpm, Some(128.0));
    assert_eq!(second.key.as_deref(), Some("8A"));
    assert_eq!(second.length_seconds, Some(200.0));
    assert_eq!(second.release_year, Some(2021));
    assert_eq!((second.rating, second.play_count), (None, None));
    assert_eq!(second.date_added, None);

    let third = &tracks[2];
    assert_eq!((third.bpm, third.length_seconds), (None, None));
    assert!(!third.length_is_integer);
    assert_eq!((third.release_year, &third.spotify_track_id), (None, &None));
}

#[test]
fn content_id_follows_the_place_without_showing_it() {
    let rows = [entry(1, 1, T0, "-1"), entry(2, 2, T0 + 60, "-1")].concat();
    let db = db(&rows);
    db.execute_batch("UPDATE history_entry SET portable_id = 'Users/someone/a.mp3'")
        .unwrap();
    let plays = list_plays(&db).unwrap();
    let id = plays[0].content_id.clone().unwrap();
    assert_eq!(plays[1].content_id.as_deref(), Some(id.as_str()));
    assert!(id.starts_with("serato:") && !id.contains("someone"), "{id}");
    let tracks = list_tracks_in_session(&db, Some("serato:1"), ZONE).unwrap();
    assert_eq!(tracks[0].content_id, Some(id));
}

#[test]
fn missing_tables_and_columns() {
    let empty = Connection::open_in_memory().unwrap();
    assert!(matches!(
        list_sessions(&empty),
        Err(HistoryError::Schema(SchemaError {
            reason: "missing_table"
        }))
    ));
    empty
        .execute_batch("CREATE TABLE history_entry (id INTEGER, name TEXT)")
        .unwrap();
    assert!(matches!(
        list_plays(&empty),
        Err(HistoryError::Schema(SchemaError {
            reason: "missing_column"
        }))
    ));
    // 任意の表と列が無くても、読める分だけ出す
    let small = Connection::open_in_memory().unwrap();
    small
        .execute_batch(&format!(
            "CREATE TABLE history_entry (id INTEGER, session_id INTEGER, start_time INTEGER, end_time INTEGER);
INSERT INTO history_entry VALUES (1, 1, {T0}, -1);"
        ))
        .unwrap();
    assert_eq!(list_sessions(&small).unwrap()[0].name, None);
    let tracks = list_tracks_in_session(&small, Some("serato:1"), ZONE).unwrap();
    assert_eq!((&tracks[0].title, &tracks[0].content_id), (&None, &None));
}
