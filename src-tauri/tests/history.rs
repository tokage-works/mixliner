//! history.rs の試験（架空の DB のみ）。
//!
//! 型が混ざった行の期待値は、削除前の Python 版と一致していた出力を写したもの。

mod common;

use std::path::Path;

use chrono::{DateTime, FixedOffset, NaiveDate, TimeZone, Utc};
use common::{
    build_closed_fixture, build_demo, build_fixture, build_odd_types, create_mini, memory_db,
    random_key, run_sql, DAY1, DAY2, DEMO_DAY, DEMO_PREVIOUS_MONTH, UNKNOWN_HISTORY,
};
use mixliner_lib::history::{
    list_plays_in_range, list_sessions, list_tracks_in_range, list_tracks_in_session, HistoryError,
};
use mixliner_lib::model::{PlayedTrack, Session};
use mixliner_lib::rb::db::open_database;
use rusqlite::Connection;
use tempfile::TempDir;

fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32, micro: u32) -> DateTime<Utc> {
    NaiveDate::from_ymd_opt(y, mo, d)
        .and_then(|date| date.and_hms_micro_opt(h, mi, s, micro))
        .map(|naive| naive.and_utc())
        .unwrap_or_else(|| panic!("日時"))
}

fn ids(tracks: &[PlayedTrack]) -> Vec<&str> {
    tracks.iter().map(|t| t.song_history_id.as_str()).collect()
}

fn open(path: &Path, key: Option<&str>) -> Connection {
    open_database(&path.to_string_lossy(), key).unwrap_or_else(|err| panic!("開けない: {err}"))
}

/// 平文の架空の DB を開く。一時フォルダは返り値と一緒に持つ
fn plain_db() -> (TempDir, Connection) {
    let dir = TempDir::new().unwrap();
    let path = build_fixture(&dir.path().join("fx"), None);
    let conn = open(&path, None);
    (dir, conn)
}

#[test]
fn sessions_are_named_counted_and_ordered() {
    let (_dir, db) = plain_db();
    let sessions = list_sessions(&db).unwrap();
    let got: Vec<Option<&str>> = sessions.iter().map(|s| s.history_id.as_deref()).collect();
    assert_eq!(
        got,
        vec![Some(UNKNOWN_HISTORY), None, Some(DAY2), Some(DAY1)]
    );
    let by_id = |id: Option<&str>| -> &Session {
        sessions
            .iter()
            .find(|s| s.history_id.as_deref() == id)
            .unwrap()
    };
    assert_eq!(by_id(Some(DAY1)).name.as_deref(), Some("2026/10/31"));
    assert_eq!(by_id(Some(DAY2)).name.as_deref(), Some("2026/11/01"));
    assert_eq!(by_id(None).name, None);
    assert_eq!(by_id(Some(UNKNOWN_HISTORY)).name, None);
    // 削除済みの hist-03 は数えない
    assert_eq!(by_id(Some(DAY1)).track_count, 9);
    assert_eq!(by_id(Some(DAY2)).track_count, 4);
    assert_eq!(by_id(None).track_count, 1);
    assert_eq!(by_id(Some(UNKNOWN_HISTORY)).track_count, 1);
    assert_eq!(by_id(Some(DAY1)).first_utc, utc(2026, 10, 31, 15, 0, 0, 0));
    assert_eq!(by_id(Some(DAY1)).last_utc, utc(2026, 10, 31, 15, 40, 0, 0));
    assert_eq!(by_id(Some(DAY2)).first_utc, utc(2026, 11, 1, 3, 0, 0, 0));
    assert_eq!(by_id(Some(DAY2)).last_utc, utc(2026, 11, 1, 3, 20, 0, 0));
}

/// npm run dev:demo の DB：-wal を残さず、デモの回がアートワークつきで読める
#[test]
fn demo_db_has_demo_session() {
    let dir = TempDir::new().unwrap();
    let path = build_demo(&dir.path().join("demo"));
    for suffix in ["-wal", "-shm"] {
        assert!(!Path::new(&format!("{}{suffix}", path.display())).exists());
    }
    let db = open(&path, None);
    let sessions = list_sessions(&db).unwrap();
    let demo = sessions
        .iter()
        .find(|s| s.history_id.as_deref() == Some(DEMO_DAY))
        .unwrap();
    assert_eq!(demo.name.as_deref(), Some("2026/11/26"));
    assert_eq!(demo.track_count, 10);
    // 固定の架空の DB の回もそのまま残る
    assert!(sessions
        .iter()
        .any(|s| s.history_id.as_deref() == Some(DAY1)));
    // 前の月の回もある（月の切り替えの確かめ用）
    let previous = sessions
        .iter()
        .find(|s| s.history_id.as_deref() == Some(DEMO_PREVIOUS_MONTH))
        .unwrap();
    assert_eq!(previous.name.as_deref(), Some("2026/10/12"));
    assert_eq!(previous.track_count, 6);
    let tracks = list_tracks_in_session(&db, Some(DEMO_DAY)).unwrap();
    assert_eq!(tracks.len(), 10);
    // 実際にかけた長さは 1〜2 分半で、曲そのものの長さより短い
    for pair in tracks.windows(2) {
        let gap = (pair[1].created_at_utc - pair[0].created_at_utc).num_seconds();
        assert!((60..=150).contains(&gap), "{gap}");
        assert!((gap as f64) < pair[0].length_seconds.unwrap());
    }
    let share = path.parent().unwrap().join("share");
    for track in &tracks {
        assert!(track.title.is_some() && track.artist.is_some() && track.bpm.is_some());
        let image = track.image_path.as_deref().unwrap();
        assert!(share.join(image.trim_start_matches('/')).is_file());
    }
}

#[test]
fn deleted_rows_are_excluded() {
    let (_dir, db) = plain_db();
    let tracks = list_tracks_in_session(&db, Some(DAY1)).unwrap();
    assert!(!ids(&tracks).contains(&"hist-03"));
    assert_eq!(tracks.len(), 9);
}

#[test]
fn rowid_inversion_is_sorted_by_created_at() {
    let (_dir, db) = plain_db();
    let tracks = list_tracks_in_session(&db, Some(DAY2)).unwrap();
    assert_eq!(
        ids(&tracks),
        vec!["hist2-01", "hist2-03", "hist2-02", "hist2-04"]
    );
    let by_id = |id: &str| tracks.iter().find(|t| t.song_history_id == id).unwrap();
    assert!(by_id("hist2-03").rowid > by_id("hist2-02").rowid);
    assert_eq!(
        by_id("hist2-02").created_at_utc,
        utc(2026, 11, 1, 3, 10, 0, 250_000)
    );
    assert!(tracks.iter().all(|t| t.history_id.as_deref() == Some(DAY2)));
}

#[test]
fn orphan_and_unknown_groups() {
    let (_dir, db) = plain_db();
    let orphan = list_tracks_in_session(&db, None).unwrap();
    assert_eq!(ids(&orphan), vec!["hist-orphan"]);
    assert_eq!(orphan[0].history_id, None);
    let unknown = list_tracks_in_session(&db, Some(UNKNOWN_HISTORY)).unwrap();
    assert_eq!(ids(&unknown), vec!["hist-unknown"]);
    assert!(list_tracks_in_session(&db, Some("nothing"))
        .unwrap()
        .is_empty());
}

#[test]
fn track_fields_and_missing_values() {
    let (_dir, db) = plain_db();
    let tracks = list_tracks_in_session(&db, Some(DAY1)).unwrap();
    let by_id = |id: &str| tracks.iter().find(|t| t.song_history_id == id).unwrap();
    let first = by_id("hist-01");
    assert_eq!(
        first.title.as_deref(),
        Some("Fixture Track With A Very Long Title (Original Mix)")
    );
    assert_eq!(
        first.artist.as_deref(),
        Some("Placeholder Unit feat. 架空シンガー")
    );
    assert_eq!(first.album.as_deref(), Some("Long Names EP"));
    assert_eq!(first.genre.as_deref(), Some("Progressive House"));
    assert_eq!(first.key.as_deref(), Some("Em"));
    assert_eq!(first.label, None);
    assert_eq!(first.bpm, Some(124.5));
    assert_eq!(first.length_seconds, Some(415.0));
    assert_eq!(first.track_no, Some(1));
    assert!(first.encrypted_fields.is_empty());
    assert_eq!(by_id("hist-02").title, None); // 空文字
    assert_eq!(by_id("hist-02").bpm, None);
    // 内容が見つからない行と ContentID が NULL の行
    assert_eq!(by_id("hist-06").title, None);
    assert_eq!(
        by_id("hist-06").content_id.as_deref(),
        Some("no-such-content")
    );
    assert_eq!(by_id("hist-07").content_id, None);
    assert_eq!(by_id("hist-07").title, None);
    let jp = &list_tracks_in_session(&db, Some(DAY2)).unwrap()[0];
    assert_eq!(
        jp.title.as_deref(),
        Some("夜明けのプラットフォーム (Extended Mix)")
    );
}

#[test]
fn spotify_row_has_id_and_encrypted_fields() {
    let (_dir, db) = plain_db();
    let tracks = list_tracks_in_session(&db, Some(DAY1)).unwrap();
    let by_id = |id: &str| tracks.iter().find(|t| t.song_history_id == id).unwrap();
    let spotify = by_id("hist-04");
    assert_eq!(spotify.title, None);
    assert_eq!(spotify.artist, None);
    assert_eq!(
        spotify.spotify_track_id.as_deref(),
        Some("7gDB5zDY7IxNmRfrJ9KR8J")
    );
    let mut fields = spotify.encrypted_fields.clone();
    fields.sort();
    assert_eq!(fields, vec!["album", "artist", "title"]);
    assert_eq!(by_id("hist-05").spotify_track_id, None);
    assert_eq!(by_id("hist-05").encrypted_fields, vec!["title"]);
}

#[test]
fn invalid_utf8_title_is_readable() {
    let (_dir, db) = plain_db();
    let tracks = list_tracks_in_session(&db, Some(DAY1)).unwrap();
    let title = tracks
        .iter()
        .find(|t| t.song_history_id == "hist-09")
        .unwrap()
        .title
        .clone();
    let title = title.unwrap();
    assert!(title.starts_with('A'));
    assert!(title.ends_with('B'));
    assert!(title.contains('\u{fffd}'));
    // Python の errors="replace" と同じ（0xe3 と 0xff がそれぞれ 1 文字の置換文字になる）
    assert_eq!(title, "A\u{fffd}\u{fffd}B");
}

#[test]
fn range_boundaries() {
    let (_dir, db) = plain_db();
    // from は含み、to は含まない
    let tracks = list_tracks_in_range(
        &db,
        utc(2026, 11, 1, 3, 5, 0, 0),
        utc(2026, 11, 1, 3, 20, 0, 0),
    )
    .unwrap();
    assert_eq!(ids(&tracks), vec!["hist2-03", "hist2-02"]);
    // ミリ秒も区別する
    let tracks = list_tracks_in_range(
        &db,
        utc(2026, 11, 1, 3, 10, 0, 250_000),
        utc(2026, 11, 1, 3, 10, 0, 250_001),
    )
    .unwrap();
    assert_eq!(ids(&tracks), vec!["hist2-02"]);
    let tracks = list_tracks_in_range(
        &db,
        utc(2026, 11, 1, 3, 10, 0, 251_000),
        utc(2026, 11, 1, 3, 20, 0, 0),
    )
    .unwrap();
    assert!(tracks.is_empty());
}

#[test]
fn range_spans_sessions_in_order() {
    let (_dir, db) = plain_db();
    let tracks = list_tracks_in_range(
        &db,
        utc(2026, 10, 31, 0, 0, 0, 0),
        utc(2026, 11, 2, 0, 0, 0, 0),
    )
    .unwrap();
    assert_eq!(tracks.len(), 9 + 4 + 2);
    let times: Vec<_> = tracks.iter().map(|t| t.created_at_utc).collect();
    let mut sorted = times.clone();
    sorted.sort();
    assert_eq!(times, sorted);
}

#[test]
fn range_accepts_non_utc_datetimes() {
    let (_dir, db) = plain_db();
    let jst = FixedOffset::east_opt(9 * 3600).unwrap();
    // 2026-11-01 12:05 JST = 03:05 UTC
    let from = jst
        .with_ymd_and_hms(2026, 11, 1, 12, 5, 0)
        .unwrap()
        .with_timezone(&Utc);
    let to = jst
        .with_ymd_and_hms(2026, 11, 1, 12, 20, 0)
        .unwrap()
        .with_timezone(&Utc);
    let tracks = list_tracks_in_range(&db, from, to).unwrap();
    assert_eq!(ids(&tracks), vec!["hist2-03", "hist2-02"]);
}

#[test]
fn without_djmd_history_names_are_none() {
    let mut mini = create_mini();
    mini.add_content("c1", "Solo");
    mini.add_history("h1", Some("c1"), Some("2026-11-01 00:00:01.000 +00:00"));
    mini.add_history("h2", Some("c1"), Some("2026-11-01 00:00:02.000 +00:00"));
    mini.add_history("h3", Some("c1"), Some("not a date"));
    let db = open_database(&mini.db_path, None).unwrap();
    let sessions = list_sessions(&db).unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].history_id, None);
    assert_eq!(sessions[0].name, None);
    // 読めない created_at の行は数えない
    assert_eq!(sessions[0].track_count, 2);
    let tracks = list_tracks_in_session(&db, None).unwrap();
    assert_eq!(ids(&tracks), vec!["h1", "h2"]);
    assert_eq!(tracks[0].title.as_deref(), Some("Solo"));
    assert_eq!(tracks[0].track_no, None);
    assert_eq!(tracks[0].artist, None);
}

#[test]
fn encrypted_database() {
    let dir = TempDir::new().unwrap();
    let key = random_key();
    let path = build_fixture(&dir.path().join("enc"), Some(&key));
    let db = open(&path, Some(&key));
    let sessions = list_sessions(&db).unwrap();
    let names: Vec<Option<&str>> = sessions.iter().map(|s| s.name.as_deref()).collect();
    assert_eq!(
        names,
        vec![None, None, Some("2026/11/01"), Some("2026/10/31")]
    );
    assert_eq!(list_tracks_in_session(&db, Some(DAY2)).unwrap().len(), 4);
}

#[test]
fn image_path_and_rating_are_read() {
    let (_dir, db) = plain_db();
    let tracks = list_tracks_in_session(&db, Some(DAY1)).unwrap();
    let by_content = |id: &str| {
        tracks
            .iter()
            .find(|t| t.content_id.as_deref() == Some(id))
            .unwrap()
    };
    let first = by_content("1000");
    assert_eq!(
        first.image_path.as_deref(),
        Some("/PIONEER/Artwork/fix/artwork.png")
    );
    assert_eq!(first.rating, Some(1));
    assert_eq!(by_content("1001").rating, Some(2)); // 1.5 は切り上げ
    assert!(tracks.iter().all(|t| t.image_path.as_deref() != Some("")));
    assert_eq!(by_content("1002").image_path, None);
    assert_eq!(by_content("1002").rating, None);
}

#[test]
fn extra_fields_are_read() {
    let (_dir, db) = plain_db();
    let tracks = list_tracks_in_session(&db, Some(DAY1)).unwrap();
    let by_content = |id: &str| {
        tracks
            .iter()
            .find(|t| t.content_id.as_deref() == Some(id))
            .unwrap()
    };
    let first = by_content("1000");
    assert_eq!(first.comment.as_deref(), Some("開幕の曲\n2行目"));
    assert_eq!(first.release_year, Some(2020));
    assert_eq!(first.play_count, Some(12));
    assert_eq!(first.date_added.as_deref(), Some("2026-10-30"));
    assert_eq!(first.remixer.as_deref(), Some("Fixture Remixer"));
    assert_eq!(first.composer.as_deref(), Some("架空作曲家"));
    assert_eq!(first.original_artist, None);
    let second = by_content("1001");
    assert_eq!(second.comment, None); // 空白だけ
    assert_eq!(second.release_year, None); // 0
    assert_eq!(second.play_count, Some(0));
    assert_eq!(second.date_added, None); // 実在しない日付
    assert_eq!(
        second.original_artist.as_deref(),
        Some("Original Placeholder")
    );
    assert_eq!(second.remixer, None);
    // 値のない曲
    let none = by_content("1002");
    assert_eq!(none.comment, None);
    assert_eq!(none.release_year, None);
    assert_eq!(none.play_count, None);
    assert_eq!(none.date_added, None);
    assert!(none.my_tags.is_empty());
}

#[test]
fn my_tags_order_dedupe_and_deleted() {
    // グループの Seq、タグの Seq の順。削除済み、同名、空の名前は除く
    let (_dir, db) = plain_db();
    let tracks = list_tracks_in_session(&db, Some(DAY2)).unwrap();
    let by_content = |id: &str| {
        tracks
            .iter()
            .find(|t| t.content_id.as_deref() == Some(id))
            .unwrap()
    };
    assert_eq!(by_content("1000").my_tags, vec!["Peak", "Dark", "Happy"]);
    assert_eq!(by_content("1001").my_tags, vec!["Happy"]);
    assert!(by_content("1005").my_tags.is_empty());
    // 範囲指定でも入る
    let ranged = list_tracks_in_range(
        &db,
        utc(2026, 11, 1, 0, 0, 0, 0),
        utc(2026, 11, 2, 0, 0, 0, 0),
    )
    .unwrap();
    assert_eq!(ranged[0].content_id.as_deref(), Some("1000"));
    assert_eq!(ranged[0].my_tags, vec!["Peak", "Dark", "Happy"]);
}

#[test]
fn plays_in_range_are_the_same_tracks_without_my_tags() {
    let (_dir, db) = plain_db();
    let (from, to) = (utc(2026, 10, 31, 0, 0, 0, 0), utc(2026, 11, 2, 0, 0, 0, 0));
    let mut tracks = list_tracks_in_range(&db, from, to).unwrap();
    assert!(tracks.iter().any(|track| !track.my_tags.is_empty()));
    for track in &mut tracks {
        track.my_tags.clear();
    }
    assert_eq!(list_plays_in_range(&db, from, to).unwrap(), tracks);
}

#[test]
fn my_tags_empty_without_tables() {
    let mut mini = create_mini();
    mini.add_content("c1", "Solo");
    mini.add_history("h1", Some("c1"), None);
    let db = open_database(&mini.db_path, None).unwrap();
    let tracks = list_tracks_in_session(&db, None).unwrap();
    assert!(tracks[0].my_tags.is_empty());
    assert_eq!(tracks[0].comment, None);
    assert_eq!(tracks[0].release_year, None);
    assert_eq!(tracks[0].play_count, None);
    assert_eq!(tracks[0].date_added, None);
    assert_eq!(tracks[0].remixer, None);
}

#[test]
fn my_tags_are_read_in_chunks_of_500_contents() {
    // IN の上限対策で 500 件ずつ読む。500 件を超えても取りこぼさない
    let db = memory_db(
        "CREATE TABLE djmdSongHistory (ID PRIMARY KEY, ContentID, created_at); \
         CREATE TABLE djmdContent (ID PRIMARY KEY, Title); \
         CREATE TABLE djmdMyTag (ID PRIMARY KEY, Seq, Name, ParentID); \
         CREATE TABLE djmdSongMyTag (ID PRIMARY KEY, MyTagID, ContentID); \
         INSERT INTO djmdMyTag VALUES ('t1', 1, 'Tag', 'root'); \
         WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 1203) \
         INSERT INTO djmdContent SELECT 'c' || i, 'T' || i FROM n; \
         WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 1203) \
         INSERT INTO djmdSongHistory SELECT 'h' || i, 'c' || i, \
           '2026-11-01 00:00:00.' || printf('%03d', i % 1000) || ' +00:00' FROM n; \
         WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 1203) \
         INSERT INTO djmdSongMyTag SELECT 's' || i, 't1', 'c' || i FROM n;",
    );
    let tracks = list_tracks_in_session(&db, None).unwrap();
    assert_eq!(tracks.len(), 1204);
    assert!(tracks.iter().all(|t| t.my_tags == vec!["Tag"]));
}

#[test]
fn schema_errors_are_reported_with_reason() {
    let db = memory_db("CREATE TABLE djmdContent (ID)");
    match list_sessions(&db) {
        Err(HistoryError::Schema(err)) => assert_eq!(err.reason, "missing_table"),
        other => panic!("missing_table のはず: {other:?}"),
    }
    // エラーのときもトランザクションを終えている（もう一度 BEGIN できる）
    run_sql(&db, "BEGIN; COMMIT");
    run_sql(&db, "CREATE TABLE djmdSongHistory (ID, ContentID)");
    // created_at がなければ空
    assert!(list_sessions(&db).unwrap().is_empty());
    assert!(list_tracks_in_session(&db, None).unwrap().is_empty());
    assert!(list_tracks_in_range(
        &db,
        utc(2026, 1, 1, 0, 0, 0, 0),
        utc(2027, 1, 1, 0, 0, 0, 0)
    )
    .unwrap()
    .is_empty());
}

// ---- schema.rs ----

#[test]
fn inspect_schema_reasons() {
    use mixliner_lib::rb::schema::inspect_schema;
    let reason = |sql: &str| -> &'static str {
        let db = memory_db(sql);
        match inspect_schema(&db) {
            Err(HistoryError::Schema(err)) => err.reason,
            other => panic!("スキーマのエラーになるはず: {other:?}"),
        }
    };
    assert_eq!(
        reason("CREATE TABLE djmdContent (ID TEXT)"),
        "missing_table"
    );
    assert_eq!(
        reason("CREATE TABLE djmdContent (ID TEXT); CREATE TABLE djmdSongHistory (ID TEXT)"),
        "missing_column"
    );
    assert_eq!(
        reason(
            "CREATE TABLE djmdContent (Title TEXT); \
             CREATE TABLE djmdSongHistory (ID TEXT, ContentID TEXT)"
        ),
        "missing_column"
    );
    assert_eq!(
        reason(
            "CREATE TABLE djmdContent (ID TEXT); \
             CREATE TABLE djmdSongHistory (ID TEXT PRIMARY KEY, ContentID TEXT) WITHOUT ROWID"
        ),
        "without_rowid"
    );
}

#[test]
fn inspect_schema_lists_known_tables_only() {
    use mixliner_lib::rb::schema::inspect_schema;
    let db = memory_db(
        "CREATE TABLE djmdContent (ID TEXT, Title TEXT); \
         CREATE TABLE djmdSongHistory (ID TEXT, ContentID TEXT, created_at TEXT); \
         CREATE TABLE djmdKey (ID TEXT, ScaleName TEXT); \
         CREATE TABLE other (x TEXT)",
    );
    let info = inspect_schema(&db).unwrap();
    assert_eq!(
        info.get("djmdContent"),
        Some(&["ID".to_string(), "Title".to_string()][..])
    );
    assert_eq!(info.get("djmdSongHistory").map(<[String]>::len), Some(3));
    assert!(info.get("djmdKey").is_some());
    assert!(info.get("djmdHistory").is_none());
    assert!(info.get("other").is_none());
}

#[test]
fn odd_value_types_are_read_by_value_type() {
    // 整数、実数、文字列、BLOB が混ざった行。期待値は削除前の Python 版（rsr.history）と一致していた
    let dir = TempDir::new().unwrap();
    let path = build_odd_types(&dir.path().join("odd"));
    let db = open(&path, None);

    let sessions = list_sessions(&db).unwrap();
    let summary: Vec<(Option<&str>, usize)> = sessions
        .iter()
        .map(|s| (s.history_id.as_deref(), s.track_count))
        .collect();
    assert_eq!(summary, [(Some("x"), 3), (Some("5"), 2), (None, 1)]);

    // 読めない created_at と削除済みの行は除かれ、残りは created_at の新しい順ではなく古い順
    let in_x = list_tracks_in_session(&db, Some("x")).unwrap();
    assert_eq!(ids(&in_x), ["h9", "h7", "h10"]);
    // 内容が無い行（contentId が表にない、BLOB の contentId）は項目がすべて空
    for t in [&in_x[0], &in_x[2]] {
        assert_eq!(t.title, None);
        assert_eq!(t.bpm, None);
        assert_eq!(t.rating, None);
    }
    assert_eq!(in_x[0].created_at_utc, utc(2026, 10, 31, 15, 0, 9, 0));
    assert_eq!(in_x[2].created_at_utc, utc(2026, 11, 1, 1, 30, 10, 0));
    assert_eq!(in_x[2].content_id, None);
    let h7 = &in_x[1];
    assert_eq!(h7.created_at_utc, utc(2026, 11, 1, 0, 0, 7, 500_000));
    assert_eq!(h7.title.as_deref(), Some("five"));
    assert_eq!(h7.bpm, Some(0.05));
    assert_eq!(h7.length_seconds, Some(5.0));
    assert!(h7.length_is_integer);
    assert_eq!(h7.rating, Some(5));

    // HistoryID が空文字の行は「履歴なし」の側に入る
    let none = list_tracks_in_session(&db, None).unwrap();
    assert_eq!(ids(&none), ["2"]);
    let t = &none[0];
    assert_eq!(t.history_id, None);
    assert_eq!(t.track_no, None);
    assert_eq!(t.title.as_deref(), Some("1e+21"));
    assert_eq!(t.artist.as_deref(), Some("Name Two"));
    assert_eq!(t.bpm, Some(124.5));
    assert_eq!(
        t.spotify_track_id.as_deref(),
        Some("7gDB5zDY7IxNmRfrJ9KR8J")
    );
    let expected_comment = format!("x{}y", char::from(10u8));
    assert_eq!(t.comment.as_deref(), Some(expected_comment.as_str()));
}

#[test]
fn closed_database_without_wal_is_read() {
    // rekordbox の終了後の状態（-wal なし。immutable=1 で開く）
    let dir = TempDir::new().unwrap();
    let key = random_key();
    let path = build_closed_fixture(&dir.path().join("fx"), Some(&key));
    assert!(!Path::new(&format!("{}-wal", path.display())).exists());
    let db = open(&path, Some(&key));
    let sessions = list_sessions(&db).unwrap();
    assert!(!sessions.is_empty());
    let total: usize = sessions.iter().map(|s| s.track_count).sum();
    assert_eq!(total, 15);
    let range = list_tracks_in_range(
        &db,
        utc(2026, 10, 31, 0, 0, 0, 0),
        utc(2026, 11, 2, 0, 0, 0, 0),
    )
    .unwrap();
    assert!(!range.is_empty());
}
