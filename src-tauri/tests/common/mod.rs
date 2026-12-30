//! 試験用の架空の master.db を作る補助。曲データはすべて架空のもの。
//!
//! tools/golden_fixture.py と同じ内容の DB を作る（Python は要らない）。
//!
//! DB への書き込みは、このファイル（試験の補助）の中だけで行う。
//! 鍵は実行時に乱数から作る（ソースに鍵の値は書かない）。
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use base64::Engine;
use rusqlite::{params, Connection};

pub const SPOTIFY_ID: &str = "7gDB5zDY7IxNmRfrJ9KR8J";
pub const DAY1: &str = "h-1031";
pub const DAY2: &str = "h-1101";
/// djmdHistory にない HistoryID
pub const UNKNOWN_HISTORY: &str = "h-missing";

/// 1x1 の単色 PNG（base64）
const PNG_1X1_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4/5/hPwAG/gL+7mYGkgAAAABJRU5ErkJggg==";

const SCHEMA: &str = "
CREATE TABLE djmdSongHistory (ID VARCHAR(255) PRIMARY KEY, HistoryID VARCHAR(255),
  ContentID VARCHAR(255), TrackNo INTEGER, rb_local_deleted TINYINT(1), created_at DATETIME,
  updated_at DATETIME);
CREATE TABLE djmdHistory (ID VARCHAR(255) PRIMARY KEY, Seq INTEGER, Name VARCHAR(255),
  Attribute INTEGER, ParentID VARCHAR(255), DateCreated VARCHAR(255), rb_local_deleted TINYINT(1),
  created_at DATETIME, updated_at DATETIME);
CREATE TABLE djmdContent (ID VARCHAR(255) PRIMARY KEY, FolderPath VARCHAR(255), Title VARCHAR(255),
  ArtistID VARCHAR(255), AlbumID VARCHAR(255), GenreID VARCHAR(255), LabelID VARCHAR(255),
  KeyID VARCHAR(255), BPM INTEGER, Length INTEGER, ImagePath VARCHAR(255), ReleaseDate VARCHAR(255),
  Rating REAL, BigNumber INTEGER, Waveform BLOB, Commnt VARCHAR(255), ReleaseYear INTEGER,
  DJPlayCount INTEGER, RemixerID VARCHAR(255), ComposerID VARCHAR(255),
  OrgArtistID VARCHAR(255), StockDate VARCHAR(255));
CREATE TABLE djmdMyTag (ID VARCHAR(255) PRIMARY KEY, Seq INTEGER, Name VARCHAR(255),
  Attribute INTEGER, ParentID VARCHAR(255), rb_local_deleted TINYINT(1));
CREATE TABLE djmdSongMyTag (ID VARCHAR(255) PRIMARY KEY, MyTagID VARCHAR(255),
  ContentID VARCHAR(255), rb_local_deleted TINYINT(1));
CREATE TABLE djmdArtist (ID VARCHAR(255) PRIMARY KEY, Name VARCHAR(255));
CREATE TABLE djmdAlbum (ID VARCHAR(255) PRIMARY KEY, Name VARCHAR(255));
CREATE TABLE djmdGenre (ID VARCHAR(255) PRIMARY KEY, Name VARCHAR(255));
CREATE TABLE djmdLabel (ID VARCHAR(255) PRIMARY KEY, Name VARCHAR(255));
CREATE TABLE djmdKey (ID VARCHAR(255) PRIMARY KEY, ScaleName VARCHAR(255));
";

const ENCRYPTED: &str = "$A7:v1:AAAAAAAAAAAAAAAAAAAAAA==:AAAAAAAA";
const ARTWORK: &str = "/PIONEER/Artwork/fix/artwork.png";

/// djmdContent の 1 行（名前の列は名前そのもの。名前表には _put_name で入れる）
struct ContentRow {
    id: &'static str,
    folder: String,
    title: &'static str,
    artist: Option<&'static str>,
    album: Option<&'static str>,
    genre: Option<&'static str>,
    label: Option<&'static str>,
    key: Option<&'static str>,
    bpm: Option<i64>,
    length: Option<i64>,
    image: Option<&'static str>,
    release_date: Option<&'static str>,
    rating: Option<f64>,
    big_number: Option<i64>,
    waveform: Option<&'static [u8]>,
}

fn content_rows() -> Vec<ContentRow> {
    let enc = ENCRYPTED;
    vec![
        ContentRow {
            id: "1000",
            folder: "C:/fixture/track-0.mp3".into(),
            title: "夜明けのプラットフォーム (Extended Mix)",
            artist: Some("フィクスチャ楽団"),
            album: Some("テスト盤 Vol.1"),
            genre: Some("Techno"),
            label: Some("Sample Label"),
            key: Some("8A"),
            bpm: Some(13200),
            length: Some(372),
            image: Some(ARTWORK),
            release_date: Some("2020-01-02"),
            rating: Some(1.0),
            big_number: Some(9_007_199_254_740_991),
            waveform: Some(&[0, 1, 2]),
        },
        ContentRow {
            id: "1001",
            folder: "C:/fixture/track-1.mp3".into(),
            title: "Fixture Track With A Very Long Title (Original Mix)",
            artist: Some("Placeholder Unit feat. 架空シンガー"),
            album: Some("Long Names EP"),
            genre: Some("Progressive House"),
            label: None,
            key: Some("Em"),
            bpm: Some(12450),
            length: Some(415),
            image: Some(ARTWORK),
            release_date: None,
            rating: Some(1.5),
            big_number: Some(0),
            waveform: None,
        },
        ContentRow {
            id: "1002",
            folder: "C:/fixture/track-2.mp3".into(),
            title: "",
            artist: Some("NoArt"),
            album: None,
            genre: None,
            label: None,
            key: Some("10B"),
            bpm: Some(0),
            length: Some(0),
            image: None,
            release_date: Some(""),
            rating: None,
            big_number: None,
            waveform: Some(&[]),
        },
        ContentRow {
            id: "1003",
            folder: format!("spotify:track:{SPOTIFY_ID}"),
            title: enc,
            artist: Some(enc),
            album: Some(enc),
            genre: None,
            label: None,
            key: None,
            bpm: Some(0),
            length: Some(236),
            image: None,
            release_date: Some(enc),
            rating: None,
            big_number: None,
            waveform: None,
        },
        ContentRow {
            id: "1004",
            folder: "spotify:track:short".into(),
            title: enc,
            artist: None,
            album: None,
            genre: None,
            label: None,
            key: None,
            bpm: None,
            length: None,
            image: Some("/PIONEER/Artwork/fix/missing.png"),
            release_date: None,
            rating: None,
            big_number: None,
            waveform: None,
        },
        ContentRow {
            id: "1005",
            folder: "C:/fixture/track-5.mp3".into(),
            title: "Bassline Test Pattern",
            artist: Some("Sample Crew"),
            album: Some("テスト盤 Vol.2"),
            genre: Some("Drum & Bass"),
            label: Some("Sample Label"),
            key: Some("2B"),
            bpm: Some(17400),
            length: Some(288),
            image: Some("/../../outside.png"),
            release_date: None,
            rating: Some(1e16),
            big_number: Some(-5),
            waveform: None,
        },
    ]
}

/// djmdHistory：ID, Name, Attribute（1 = フォルダ、0 = 履歴プレイリスト）, ParentID
const HISTORY_TREE: [(&str, &str, i64, &str); 5] = [
    ("h-2026", "2026", 1, "root"),
    ("h-10", "10", 1, "h-2026"),
    ("h-1031", "31", 0, "h-10"),
    ("h-11", "11", 1, "h-2026"),
    ("h-1101", "01", 0, "h-11"),
];

/// ID, ContentID, rb_local_deleted, created_at（DAY1。古い順）
const HISTORY: [(&str, Option<&str>, Option<i64>, &str); 10] = [
    (
        "hist-01",
        Some("1001"),
        Some(0),
        "2026-10-31 15:00:00.000 +00:00",
    ),
    (
        "hist-02",
        Some("1002"),
        None,
        "2026-10-31 15:05:00.000 +00:00",
    ),
    (
        "hist-03",
        Some("1000"),
        Some(1),
        "2026-10-31 15:10:00.000 +00:00",
    ),
    (
        "hist-04",
        Some("1003"),
        Some(0),
        "2026-10-31 15:15:00.000 +00:00",
    ),
    (
        "hist-05",
        Some("1004"),
        Some(0),
        "2026-10-31 15:20:00.000 +00:00",
    ),
    (
        "hist-06",
        Some("no-such-content"),
        Some(0),
        "2026-10-31 15:25:00.000 +00:00",
    ),
    ("hist-07", None, Some(0), "2026-10-31 15:30:00.000 +00:00"),
    (
        "hist-08",
        Some("1005"),
        Some(0),
        "2026-10-31 15:35:00.000 +00:00",
    ),
    (
        "hist-09",
        Some("1006"),
        Some(0),
        "2026-10-31 15:37:00.000 +00:00",
    ),
    (
        "hist-10",
        Some("1000"),
        Some(0),
        "2026-10-31 15:40:00.000 +00:00",
    ),
];

/// 追加の項目：ID, Commnt, ReleaseYear, DJPlayCount, Remixer, Composer, OrgArtist
type Extra = (
    &'static str,
    Option<&'static str>,
    Option<i64>,
    Option<i64>,
    Option<&'static str>,
    Option<&'static str>,
    Option<&'static str>,
);
const EXTRA: [Extra; 3] = [
    (
        "1000",
        Some("  開幕の曲\n2行目  "),
        Some(2020),
        Some(12),
        Some("Fixture Remixer"),
        Some("架空作曲家"),
        None,
    ),
    (
        "1001",
        Some("   "),
        Some(0),
        Some(0),
        None,
        None,
        Some("Original Placeholder"),
    ),
    (
        "1005",
        None,
        Some(2019),
        Some(3),
        None,
        Some("架空作曲家"),
        None,
    ),
];

/// djmdMyTag：ID, Seq, Name, Attribute（1 = グループ）, ParentID, rb_local_deleted
/// グループは Energy（Seq 1）が Mood（Seq 2）より先
const MYTAGS: [(&str, i64, &str, i64, &str, i64); 9] = [
    ("mt-mood", 2, "Mood", 1, "root", 0),
    ("mt-energy", 1, "Energy", 1, "root", 0),
    ("mt-dark", 1, "Dark", 0, "mt-mood", 0),
    ("mt-happy", 2, "Happy", 0, "mt-mood", 0),
    ("mt-removed", 3, "Removed", 0, "mt-mood", 1),
    ("mt-empty", 4, "", 0, "mt-mood", 0),
    ("mt-warmup", 1, "Warm-up", 0, "mt-energy", 0),
    ("mt-peak", 2, "Peak", 0, "mt-energy", 0),
    // 別のグループにある同じ名前
    ("mt-dark2", 3, "Dark", 0, "mt-energy", 0),
];
/// djmdSongMyTag：ID, MyTagID, ContentID, rb_local_deleted
const SONG_MYTAGS: [(&str, &str, &str, i64); 9] = [
    ("smt-01", "mt-happy", "1000", 0),
    ("smt-02", "mt-peak", "1000", 0),
    ("smt-03", "mt-dark", "1000", 0),
    ("smt-04", "mt-dark2", "1000", 0),
    // 削除済みの紐付け、削除済みのタグ
    ("smt-05", "mt-warmup", "1000", 1),
    ("smt-06", "mt-removed", "1000", 0),
    ("smt-07", "mt-happy", "1001", 0),
    ("smt-08", "mt-empty", "1001", 0),
    ("smt-09", "mt-peak", "1001", 1),
];

/// 2 つ目のセッション（DAY2）。追加した順（rowid）と created_at の順が食い違う行を含む。
/// ID, ContentID, created_at（追加順）
const HISTORY2: [(&str, &str, &str); 4] = [
    ("hist2-01", "1000", "2026-11-01 03:00:00.000 +00:00"),
    ("hist2-02", "1001", "2026-11-01 03:10:00.250 +00:00"),
    // 後から追加したのに created_at は hist2-02 より前
    ("hist2-03", "1005", "2026-11-01 03:05:00.000 +00:00"),
    ("hist2-04", "1000", "2026-11-01 03:20:00.000 +00:00"),
];
/// HistoryID が NULL の行 / djmdHistory にない HistoryID の行
const ORPHAN: (&str, &str, &str) = ("hist-orphan", "1005", "2026-11-01 04:00:00.000 +00:00");
const UNKNOWN: (&str, &str, &str) = ("hist-unknown", "1001", "2026-11-01 05:00:00.000 +00:00");

fn png_1x1() -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(PNG_1X1_BASE64)
        .unwrap_or_else(|_| panic!("固定の PNG"))
}

/// 乱数から 64 桁の 16 進の鍵を作る
pub fn random_key() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).unwrap_or_else(|_| panic!("乱数を取れない"));
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 名前表に行を入れて、その ID を返す
fn put_name(db: &Connection, table: &str, column: &str, value: Option<&str>) -> Option<String> {
    let value = value?;
    let row_id = format!("{table}-{value}");
    db.execute(
        &format!("INSERT OR IGNORE INTO {table} (ID, {column}) VALUES (?1, ?2)"),
        params![row_id, value],
    )
    .unwrap_or_else(|_| panic!("名前表への書き込み"));
    Some(row_id)
}

fn set_key(db: &Connection, key: Option<&str>) {
    if let Some(key) = key {
        db.execute_batch(&format!("PRAGMA key = '{}'", key.replace('\'', "''")))
            .unwrap_or_else(|_| panic!("鍵の設定"));
    }
}

fn exec(db: &Connection, sql: &str, params: &[&dyn rusqlite::ToSql]) {
    db.execute(sql, params)
        .unwrap_or_else(|err| panic!("書き込み: {err}"));
}

/// 固定の内容を書き込んだ接続を返す。開いたままにすると -wal が残る。
pub fn build_writer(db_path: &Path, key: Option<&str>) -> Connection {
    let db = Connection::open(db_path).unwrap_or_else(|_| panic!("書き込み用に開く"));
    set_key(&db, key);
    db.execute_batch("PRAGMA journal_mode=WAL")
        .unwrap_or_else(|_| panic!("WAL"));
    db.execute_batch("PRAGMA wal_autocheckpoint=0")
        .unwrap_or_else(|_| panic!("自動の書き戻し"));
    db.execute_batch(SCHEMA)
        .unwrap_or_else(|_| panic!("スキーマ"));
    db.execute_batch("BEGIN")
        .unwrap_or_else(|_| panic!("BEGIN"));
    for row in content_rows() {
        let artist = put_name(&db, "djmdArtist", "Name", row.artist);
        let album = put_name(&db, "djmdAlbum", "Name", row.album);
        let genre = put_name(&db, "djmdGenre", "Name", row.genre);
        let label = put_name(&db, "djmdLabel", "Name", row.label);
        let key_id = put_name(&db, "djmdKey", "ScaleName", row.key);
        exec(
            &db,
            "INSERT INTO djmdContent (ID, FolderPath, Title, ArtistID, AlbumID, GenreID, LabelID, \
             KeyID, BPM, Length, ImagePath, ReleaseDate, Rating, BigNumber, Waveform) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            &[
                &row.id,
                &row.folder,
                &row.title,
                &artist,
                &album,
                &genre,
                &label,
                &key_id,
                &row.bpm,
                &row.length,
                &row.image,
                &row.release_date,
                &row.rating,
                &row.big_number,
                &row.waveform,
            ],
        );
    }
    for (id, comment, year, plays, remixer, composer, org) in EXTRA {
        let remixer = put_name(&db, "djmdArtist", "Name", remixer);
        let composer = put_name(&db, "djmdArtist", "Name", composer);
        let org = put_name(&db, "djmdArtist", "Name", org);
        exec(
            &db,
            "UPDATE djmdContent SET Commnt = ?1, ReleaseYear = ?2, DJPlayCount = ?3, \
             RemixerID = ?4, ComposerID = ?5, OrgArtistID = ?6 WHERE ID = ?7",
            &[&comment, &year, &plays, &remixer, &composer, &org, &id],
        );
    }
    // 追加日：実在する日付、形が違う値、実在しない日付、NULL（1002 ほか）
    for (id, date) in [
        ("1000", Some("2026-10-30")),
        ("1001", Some("2026-02-30")),
        ("1005", Some(" 2025-12-17 ")),
        ("1004", Some("12/17/2025")),
    ] {
        exec(
            &db,
            "UPDATE djmdContent SET StockDate = ?1 WHERE ID = ?2",
            &[&date, &id],
        );
    }
    for tag in MYTAGS {
        exec(
            &db,
            "INSERT INTO djmdMyTag (ID, Seq, Name, Attribute, ParentID, rb_local_deleted) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            &[&tag.0, &tag.1, &tag.2, &tag.3, &tag.4, &tag.5],
        );
    }
    for link in SONG_MYTAGS {
        exec(
            &db,
            "INSERT INTO djmdSongMyTag (ID, MyTagID, ContentID, rb_local_deleted) \
             VALUES (?1, ?2, ?3, ?4)",
            &[&link.0, &link.1, &link.2, &link.3],
        );
    }
    // 不正な UTF-8 を含む曲名
    db.execute_batch(
        "INSERT INTO djmdContent (ID, Title) VALUES ('1006', CAST(x'41e3ff42' AS TEXT))",
    )
    .unwrap_or_else(|_| panic!("不正な UTF-8 の曲名"));
    for (seq, (id, name, attribute, parent)) in HISTORY_TREE.iter().enumerate() {
        exec(
            &db,
            "INSERT INTO djmdHistory (ID, Seq, Name, Attribute, ParentID, DateCreated, \
             rb_local_deleted, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, '2026-10-31', 0, \
             '2026-10-31 00:00:00.000 +00:00', '2026-10-31 00:00:00.000 +00:00')",
            &[id, &(seq as i64 + 1), name, attribute, parent],
        );
    }
    let song_sql = "INSERT INTO djmdSongHistory (ID, HistoryID, ContentID, TrackNo, \
                    rb_local_deleted, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";
    for (index, (id, content_id, deleted, created)) in HISTORY.iter().enumerate() {
        let track_no = index as i64 + 1;
        exec(
            &db,
            song_sql,
            &[id, &DAY1, content_id, &track_no, deleted, created, created],
        );
    }
    for (index, (id, content_id, created)) in HISTORY2.iter().enumerate() {
        let track_no = index as i64 + 1;
        exec(
            &db,
            song_sql,
            &[id, &DAY2, content_id, &track_no, &0i64, created, created],
        );
    }
    let orphan_history: Option<&str> = None;
    for (history_id, (id, content_id, created)) in
        [(orphan_history, ORPHAN), (Some(UNKNOWN_HISTORY), UNKNOWN)]
    {
        exec(
            &db,
            song_sql,
            &[
                &id,
                &history_id,
                &content_id,
                &1i64,
                &0i64,
                &created,
                &created,
            ],
        );
    }
    db.execute_batch("COMMIT")
        .unwrap_or_else(|_| panic!("COMMIT"));
    db
}

/// dest に master.db、-wal、share を作る。書き込み接続は残さない。key を渡すと暗号化する。
/// master.db のパスを返す。
pub fn build_fixture(dest: &Path, key: Option<&str>) -> PathBuf {
    fs::create_dir_all(dest).unwrap_or_else(|_| panic!("フォルダを作る"));
    let art_dir = dest
        .join("share")
        .join("PIONEER")
        .join("Artwork")
        .join("fix");
    fs::create_dir_all(&art_dir).unwrap_or_else(|_| panic!("フォルダを作る"));
    fs::write(art_dir.join("artwork.png"), png_1x1()).unwrap_or_else(|_| panic!("png"));
    fs::write(dest.join("outside.png"), png_1x1()).unwrap_or_else(|_| panic!("png"));
    let work = tempfile::Builder::new()
        .prefix("mixliner-golden-")
        .tempdir()
        .unwrap_or_else(|_| panic!("作業フォルダ"));
    let source = work.path().join("master.db");
    let writer = build_writer(&source, key);
    fs::copy(&source, dest.join("master.db")).unwrap_or_else(|_| panic!("master.db のコピー"));
    fs::copy(
        work.path().join("master.db-wal"),
        dest.join("master.db-wal"),
    )
    .unwrap_or_else(|_| panic!("-wal のコピー"));
    drop(writer);
    dest.join("master.db")
}

/// -wal のない DB（rekordbox の終了後の状態）を作る。checkpoint してから -wal と -shm を消す。
pub fn build_closed_fixture(dest: &Path, key: Option<&str>) -> PathBuf {
    let path = build_fixture(dest, key);
    {
        let db = Connection::open(&path).unwrap_or_else(|_| panic!("書き戻し用に開く"));
        set_key(&db, key);
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap_or_else(|_| panic!("書き戻し"));
    }
    for suffix in ["-wal", "-shm"] {
        let side = PathBuf::from(format!("{}{suffix}", path.display()));
        if side.exists() {
            fs::remove_file(&side).unwrap_or_else(|_| panic!("副ファイルを消す"));
        }
    }
    path
}

/// 履歴への反映時間の設定を置く（Python と同じ場所）。
pub fn write_pioneer(app_data: &Path) {
    let dir = app_data.join("Pioneer").join("rekordbox6");
    fs::create_dir_all(&dir).unwrap_or_else(|_| panic!("フォルダを作る"));
    fs::write(
        dir.join("rekordbox3.settings"),
        "<PROPERTIES>\n  <VALUE name=\"playedTime\" val=\"15\"/>\n</PROPERTIES>\n",
    )
    .unwrap_or_else(|_| panic!("rekordbox3.settings"));
}

/// 固定の入力一式
pub struct Fixture {
    pub root: PathBuf,
    pub db_path: PathBuf,
    pub app_data: PathBuf,
    pub key: Option<String>,
}

/// Python の golden_fixture.py の main と同じ配置で作る。
/// root/appdata（rekordbox3.settings）と root/fixture（master.db、-wal、share）。
pub fn make_fixture(root: &Path, key: Option<&str>) -> Fixture {
    let app_data = root.join("appdata");
    write_pioneer(&app_data);
    let db_path = build_fixture(&root.join("fixture"), key);
    Fixture {
        root: root.to_path_buf(),
        db_path,
        app_data,
        key: key.map(str::to_string),
    }
}

// ---- rekordbox のない環境で画面を確かめるためのデモの DB（examples/demo_db.rs） ----

/// デモの回の HistoryID（2026/11/26。10 曲）
pub const DEMO_DAY: &str = "h-1126";
/// 前の月のデモの回の HistoryID（2026/10/12。6 曲）。月の切り替えを確かめるため
pub const DEMO_PREVIOUS_MONTH: &str = "h-1012";
/// デモの回で、曲を実際にかけた長さ（秒、次の曲までの間隔）。曲そのものの長さより短い（1〜2 分半）
pub const DEMO_GAPS: [i64; 9] = [92, 118, 75, 140, 104, 66, 131, 88, 147];

/// デモの曲：曲名, アーティスト, アルバム, ジャンル, レーベル, キー, BPM, 長さ（秒）, アートワークの 2 色
type DemoTrack = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    f64,
    i64,
    [u8; 3],
    [u8; 3],
);
/// すべて架空の曲名と名前
const DEMO_TRACKS: [DemoTrack; 10] = [
    (
        "Opening Lights",
        "Aster Field",
        "First Signals",
        "Deep House",
        "Quiet Harbor",
        "8A",
        120.0,
        368,
        [32, 64, 160],
        [120, 200, 255],
    ),
    (
        "真夜中のメトロノーム",
        "ミナト灯台",
        "夜行列車 EP",
        "House",
        "Quiet Harbor",
        "Am",
        122.0,
        402,
        [200, 60, 90],
        [255, 190, 120],
    ),
    (
        "Glass Garden (Extended Mix)",
        "Nova Parcel",
        "Greenhouse",
        "Progressive House",
        "Lumen Works",
        "10B",
        124.0,
        455,
        [20, 120, 90],
        [200, 255, 170],
    ),
    (
        "Paper Planets",
        "Kite & Compass",
        "Paper Planets",
        "Tech House",
        "Lumen Works",
        "5A",
        125.0,
        331,
        [90, 40, 160],
        [255, 120, 220],
    ),
    (
        "ネオンの坂道",
        "白昼夢通信",
        "ネオンの坂道",
        "Techno",
        "Signal Yard",
        "F#m",
        128.0,
        389,
        [10, 10, 40],
        [0, 230, 255],
    ),
    (
        "Undertow",
        "Harbor Unit feat. 霧島ユウ",
        "Tides",
        "Techno",
        "Signal Yard",
        "2A",
        130.0,
        420,
        [0, 40, 60],
        [60, 160, 200],
    ),
    (
        "Sunday Static (Club Edit)",
        "Low Orbit Club",
        "Static Days",
        "Breaks",
        "Pulse Kitchen",
        "11B",
        132.0,
        298,
        [240, 140, 20],
        [255, 240, 150],
    ),
    (
        "Afterglow Machine",
        "Aster Field",
        "First Signals",
        "Progressive House",
        "Quiet Harbor",
        "Db",
        126.5,
        377,
        [120, 20, 40],
        [255, 100, 60],
    ),
    (
        "Long Way Home Through The Sleeping City (Original Mix)",
        "The Midnight Cartographers",
        "Maps For Nobody",
        "Melodic Techno",
        "Pulse Kitchen",
        "9A",
        123.0,
        512,
        [30, 30, 30],
        [180, 180, 200],
    ),
    (
        "おやすみの合図",
        "ミナト灯台",
        "夜行列車 EP",
        "Ambient",
        "Quiet Harbor",
        "C",
        92.0,
        264,
        [250, 220, 230],
        [140, 170, 255],
    ),
];

/// 2 色のななめのグラデーションに円を重ねた画像（PNG）。ぼかしても色の違いが見えるように
fn demo_artwork(from: [u8; 3], to: [u8; 3]) -> Vec<u8> {
    const SIZE: u32 = 240;
    let mut data = Vec::with_capacity((SIZE * SIZE * 3) as usize);
    let center = SIZE as f64 * 0.62;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let t = (x + y) as f64 / (2 * (SIZE - 1)) as f64;
            let dx = x as f64 - center;
            let dy = y as f64 - center * 0.8;
            let in_circle = (dx * dx + dy * dy).sqrt() < SIZE as f64 * 0.22;
            for channel in 0..3 {
                let base = from[channel] as f64 * (1.0 - t) + to[channel] as f64 * t;
                let value = if in_circle { 255.0 - base * 0.5 } else { base };
                data.push(value.round().clamp(0.0, 255.0) as u8);
            }
        }
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, SIZE, SIZE);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .unwrap_or_else(|_| panic!("PNG のヘッダー"));
        writer
            .write_image_data(&data)
            .unwrap_or_else(|_| panic!("PNG の画素"));
    }
    out
}

/// デモの回を 1 つ足す。曲は DEMO_TRACKS の番号（0 から）で選び、DEMO_GAPS の間隔で並べる。
fn insert_demo_session(
    db: &Connection,
    history_id: &str,
    name: &str,
    parent: &str,
    start: chrono::NaiveDateTime,
    track_numbers: &[usize],
) {
    let date = start.format("%Y-%m-%d").to_string();
    exec(
        db,
        "INSERT INTO djmdHistory (ID, Seq, Name, Attribute, ParentID, DateCreated, \
         rb_local_deleted, created_at, updated_at) VALUES (?1, 9, ?2, 0, ?3, ?4, 0, \
         ?4 || ' 00:00:00.000 +00:00', ?4 || ' 00:00:00.000 +00:00')",
        &[&history_id, &name, &parent, &date],
    );
    let mut offset = 0i64;
    for (position, number) in track_numbers.iter().enumerate() {
        let created = (start + chrono::Duration::seconds(offset))
            .format("%Y-%m-%d %H:%M:%S.000 +00:00")
            .to_string();
        exec(
            db,
            "INSERT INTO djmdSongHistory (ID, HistoryID, ContentID, TrackNo, \
             rb_local_deleted, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 0, ?5, ?5)",
            &[
                &format!("{history_id}-{:02}", position + 1),
                &history_id,
                &format!("demo-{:02}", number + 1),
                &(position as i64 + 1),
                &created,
            ],
        );
        offset += DEMO_GAPS[position % DEMO_GAPS.len()];
    }
}

/// デモの曲の追加日（djmdContent.StockDate。曲の番号は DEMO_TRACKS の順）。
/// 年ごとのランキングで、期間内に追加した曲とそうでない曲が混ざるようにしている
const DEMO_STOCK_DATES: [&str; 10] = [
    "2024-06-15",
    "2025-03-02",
    "2025-07-21",
    "2026-01-05",
    "2023-11-30",
    "2026-05-12",
    "2025-12-24",
    "2022-09-09",
    "2026-08-01",
    "2025-10-10",
];

/// ランキング用に足すデモの回：年, 月, 日, 曲の番号。同じ曲が何度も出て、年ごとに順位が変わる。
/// 11 時 UTC（日本時間の 20 時）に始める
const DEMO_RANKING_DAYS: [(i32, u32, u32, &[usize]); 8] = [
    (2025, 3, 8, &[0, 1, 2, 3, 4]),
    (2025, 5, 17, &[0, 2, 4, 6, 8]),
    (2025, 8, 23, &[0, 1, 3, 5, 7, 9]),
    (2025, 12, 27, &[0, 2, 3, 6, 7]),
    (2026, 1, 18, &[0, 3, 5, 6]),
    (2026, 3, 14, &[0, 2, 3, 8, 9]),
    (2026, 6, 6, &[3, 0, 2, 7]),
    (2026, 9, 19, &[0, 3, 2, 4, 1]),
];

/// 履歴のフォルダ（年、月）を足す。すでにあれば足さない
fn insert_demo_folder(db: &Connection, id: &str, name: &str, parent: &str, date: &str) {
    exec(
        db,
        "INSERT OR IGNORE INTO djmdHistory (ID, Seq, Name, Attribute, ParentID, DateCreated, \
         rb_local_deleted, created_at, updated_at) VALUES (?1, 9, ?2, 1, ?3, ?4, 0, \
         ?4 || ' 00:00:00.000 +00:00', ?4 || ' 00:00:00.000 +00:00')",
        &[&id, &name, &parent, &date],
    );
}

/// ランキングの確かめ用に、2025 年と 2026 年の回を足す（DEMO_RANKING_DAYS）。
fn insert_demo_ranking_days(db: &Connection) {
    for (year, month, day, tracks) in DEMO_RANKING_DAYS {
        let year_id = format!("h-{year}");
        let month_id = format!("h-{year}-{month:02}");
        let date = format!("{year}-{month:02}-{day:02}");
        // 2026 年のフォルダは固定の架空の DB にあるので、足されない（INSERT OR IGNORE）
        insert_demo_folder(db, &year_id, &year.to_string(), "root", &date);
        insert_demo_folder(db, &month_id, &format!("{month:02}"), &year_id, &date);
        insert_demo_session(
            db,
            &format!("h-{year}-{month:02}{day:02}"),
            &format!("{day:02}"),
            &month_id,
            demo_start(year, month, day, 11),
            tracks,
        );
    }
}

fn demo_start(year: i32, month: u32, day: u32, hour: u32) -> chrono::NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(year, month, day)
        .and_then(|date| date.and_hms_opt(hour, 0, 0))
        .unwrap_or_else(|| panic!("日時"))
}

/// dest に、平文のデモの DB（master.db と share）を作る。-wal は残さない（rekordbox の終了後と同じ形）。
/// 中身は固定の架空の DB（端の場合の確かめ用）に、アートワークつきのデモの回を 2 つ
/// （DEMO_DAY と DEMO_PREVIOUS_MONTH）と、ランキングの確かめ用の 2025 年、2026 年の回（DEMO_RANKING_DAYS）を
/// 足したもの。master.db のパスを返す。
pub fn build_demo(dest: &Path) -> PathBuf {
    fs::create_dir_all(dest).unwrap_or_else(|_| panic!("フォルダを作る"));
    let path = build_fixture(dest, None);
    let art_dir = dest
        .join("share")
        .join("PIONEER")
        .join("Artwork")
        .join("demo");
    fs::create_dir_all(&art_dir).unwrap_or_else(|_| panic!("フォルダを作る"));
    {
        let db = Connection::open(&path).unwrap_or_else(|_| panic!("書き込み用に開く"));
        db.execute_batch("BEGIN")
            .unwrap_or_else(|_| panic!("BEGIN"));
        for (index, (title, artist, album, genre, label, key, bpm, length, from, to)) in
            DEMO_TRACKS.iter().enumerate()
        {
            let number = index + 1;
            let content_id = format!("demo-{number:02}");
            let file = format!("demo-{number:02}.png");
            fs::write(art_dir.join(&file), demo_artwork(*from, *to))
                .unwrap_or_else(|_| panic!("png"));
            let image = format!("/PIONEER/Artwork/demo/{file}");
            let artist_id = put_name(&db, "djmdArtist", "Name", Some(artist));
            let album_id = put_name(&db, "djmdAlbum", "Name", Some(album));
            let genre_id = put_name(&db, "djmdGenre", "Name", Some(genre));
            let label_id = put_name(&db, "djmdLabel", "Name", Some(label));
            let key_id = put_name(&db, "djmdKey", "ScaleName", Some(key));
            let bpm = (bpm * 100.0).round() as i64;
            let folder = format!("C:/demo/{content_id}.mp3");
            let year = 2020 + (index as i64 % 6);
            exec(
                &db,
                "INSERT INTO djmdContent (ID, FolderPath, Title, ArtistID, AlbumID, GenreID, \
                 LabelID, KeyID, BPM, Length, ImagePath, ReleaseYear, DJPlayCount, StockDate) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                &[
                    &content_id,
                    &folder,
                    title,
                    &artist_id,
                    &album_id,
                    &genre_id,
                    &label_id,
                    &key_id,
                    &bpm,
                    length,
                    &image,
                    &year,
                    &(number as i64),
                    &DEMO_STOCK_DATES[index % DEMO_STOCK_DATES.len()],
                ],
            );
        }
        // 11 時 UTC は日本時間の 20 時、12 時 UTC は 21 時
        let all: Vec<usize> = (0..DEMO_TRACKS.len()).collect();
        insert_demo_session(
            &db,
            DEMO_DAY,
            "26",
            "h-11",
            demo_start(2026, 11, 26, 11),
            &all,
        );
        insert_demo_session(
            &db,
            DEMO_PREVIOUS_MONTH,
            "12",
            "h-10",
            demo_start(2026, 10, 12, 12),
            &[2, 4, 5, 6, 7, 8],
        );
        insert_demo_ranking_days(&db);
        db.execute_batch("COMMIT")
            .unwrap_or_else(|_| panic!("COMMIT"));
        // -wal を本体に書き戻して、WAL をやめる（-wal と -shm を残さない）
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE")
            .unwrap_or_else(|_| panic!("書き戻し"));
    }
    for suffix in ["-wal", "-shm"] {
        let side = PathBuf::from(format!("{}{suffix}", path.display()));
        if side.exists() {
            fs::remove_file(&side).unwrap_or_else(|_| panic!("副ファイルを消す"));
        }
    }
    path
}

/// フォルダの直下のファイル名（並べ替え済み）
pub fn file_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap_or_else(|_| panic!("フォルダを読む"))
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// 必要な表だけを持つ小さな DB（Python の watcher_fixtures.create_fixture の既定）。
/// 書き込み接続を開いたままにして -wal を維持する。
pub struct Mini {
    pub dir: tempfile::TempDir,
    pub db_path: String,
    pub writer: Connection,
    seq: u32,
}

pub fn create_mini() -> Mini {
    let dir = tempfile::Builder::new()
        .prefix("mixliner-mini-")
        .tempdir()
        .unwrap_or_else(|_| panic!("作業フォルダ"));
    let db_path = dir.path().join("master.db");
    let writer = Connection::open(&db_path).unwrap_or_else(|_| panic!("書き込み用に開く"));
    writer
        .execute_batch("PRAGMA journal_mode = WAL")
        .unwrap_or_else(|_| panic!("WAL"));
    writer
        .execute_batch(
            "CREATE TABLE djmdSongHistory (ID VARCHAR(255) PRIMARY KEY, ContentID VARCHAR(255), \
             created_at DATETIME, rb_local_deleted TINYINT(1)); \
             CREATE TABLE djmdContent (ID VARCHAR(255) PRIMARY KEY, Title VARCHAR(255), \
             ArtistID VARCHAR(255), AlbumID VARCHAR(255), KeyID VARCHAR(255), \
             GenreID VARCHAR(255), LabelID VARCHAR(255), BPM INTEGER, Length INTEGER, \
             ImagePath VARCHAR(255), FolderPath VARCHAR(255), Blob BLOB); \
             CREATE TABLE djmdArtist (ID VARCHAR(255) PRIMARY KEY, Name VARCHAR(255)); \
             CREATE TABLE djmdAlbum (ID VARCHAR(255) PRIMARY KEY, Name VARCHAR(255)); \
             CREATE TABLE djmdKey (ID VARCHAR(255) PRIMARY KEY, ScaleName VARCHAR(255)); \
             CREATE TABLE djmdGenre (ID VARCHAR(255) PRIMARY KEY, Name VARCHAR(255)); \
             CREATE TABLE djmdLabel (ID VARCHAR(255) PRIMARY KEY, Name VARCHAR(255));",
        )
        .unwrap_or_else(|_| panic!("スキーマ"));
    Mini {
        dir,
        db_path: db_path.to_string_lossy().into_owned(),
        writer,
        seq: 0,
    }
}

impl Mini {
    pub fn add_content(&self, id: &str, title: &str) {
        exec(
            &self.writer,
            "INSERT INTO djmdContent (ID, Title) VALUES (?1, ?2)",
            &[&id, &title],
        );
    }

    /// created_at を省略すると、2026-11-01 00:00:NN.000 を順に振る
    pub fn add_history(&mut self, id: &str, content_id: Option<&str>, created_at: Option<&str>) {
        let created = created_at.map(str::to_string).unwrap_or_else(|| {
            let text = format!("2026-11-01 00:00:{:02}.000 +00:00", self.seq);
            self.seq += 1;
            text
        });
        exec(
            &self.writer,
            "INSERT INTO djmdSongHistory (ID, ContentID, created_at) VALUES (?1, ?2, ?3)",
            &[&id, &content_id, &created],
        );
    }
}

/// 列に型の宣言がない DB を作る。値の型（整数、実数、文字列、BLOB）を Python 版と同じに分けて
/// いるかを確かめるための、型が混ざった行を入れる。-wal は残さない（immutable で開ける）。
pub fn build_odd_types(dest: &Path) -> PathBuf {
    fs::create_dir_all(dest).unwrap_or_else(|_| panic!("フォルダを作る"));
    let path = dest.join("master.db");
    let db = Connection::open(&path).unwrap_or_else(|_| panic!("書き込み用に開く"));
    db.execute_batch(
        "CREATE TABLE djmdSongHistory (ID PRIMARY KEY, HistoryID, ContentID, TrackNo, \
           created_at, rb_local_deleted); \
         CREATE TABLE djmdContent (ID PRIMARY KEY, Title, BPM, Length, FolderPath, ImagePath, \
           Rating, Commnt, ReleaseYear, DJPlayCount, ArtistID, AlbumID, KeyID, GenreID, LabelID); \
         CREATE TABLE djmdArtist (ID PRIMARY KEY, Name); \
         CREATE TABLE djmdKey (ID PRIMARY KEY, ScaleName); \
         INSERT INTO djmdArtist VALUES ('a1', 77), ('a2', 'Name Two'); \
         INSERT INTO djmdKey VALUES ('k1', 1.5); \
         INSERT INTO djmdContent VALUES \
           ('c1', 42, '12450', 12.5, x'0102', '', '3', 123, 2020.0, 5.0, 'a1', NULL, 'k1', NULL, NULL), \
           ('c2', 1e21, 12450.0, 'x', 'spotify:track:7gDB5zDY7IxNmRfrJ9KR8J', 5, x'33', \
              char(12288) || ' x' || char(10) || 'y ' || char(31), 10000, -1, 'a2', NULL, NULL, NULL, NULL), \
           ('c3', 'x', -1, 1e999, NULL, '/a/b.png', 76.5, '   ', 9999, 0, NULL, NULL, NULL, NULL, NULL), \
           ('c4', '', 0, 0, NULL, NULL, 3, NULL, 1, 1, NULL, NULL, NULL, NULL, NULL), \
           ('c5', 'five', 5, 5, NULL, NULL, 255.0, NULL, 0, NULL, NULL, NULL, NULL, NULL, NULL); \
         INSERT INTO djmdSongHistory VALUES \
           (1, 5, 'c1', 1.0, '2026-11-01 00:00:01.000 +00:00', NULL), \
           (2, '', 'c2', '2', '2026-11-01T00:00:02Z', 0), \
           ('h3', 5, 'c3', 3, '2026-11-01T09:00:03+09:00', '1'), \
           ('h4', NULL, 'c4', NULL, 20261101, 0), \
           ('h5', 'x', 'c5', 5, 'junk', 0), \
           ('h6', 'x', 'c5', 6, '2026-11-01 00:00:06.123456789', 0), \
           ('h7', 'x', 'c5', 7, '2026-11-01 00:00:07.5', 2), \
           ('h8', 'x', 1, 8, '2026-11-01 00:00:08', 1), \
           ('h9', 'x', 'nope', 9, ' 2026-11-01 00:00:09 +0900 ', NULL), \
           ('h10', 'x', x'6331', 10, '2026-11-01 00:00:10.000 -01:30', 0)",
    )
    .unwrap_or_else(|_| panic!("型の混ざった行"));
    path
}

/// メモリ上の使い捨ての DB を作って、sql を実行する（表の欠けなどの試験用）。
pub fn memory_db(sql: &str) -> Connection {
    let db = Connection::open_in_memory().unwrap_or_else(|_| panic!("メモリ上の DB"));
    run_sql(&db, sql);
    db
}

/// sql を実行する（試験の補助）。
pub fn run_sql(db: &Connection, sql: &str) {
    db.execute_batch(sql)
        .unwrap_or_else(|err| panic!("SQL の実行: {err}"));
}

// ---- Serato DJ の履歴 ----

const SERATO_SCHEMA: &str = "
CREATE TABLE history_session (id INTEGER PRIMARY KEY AUTOINCREMENT, start_time INTEGER NOT NULL,
  end_time INTEGER, name TEXT);
CREATE TABLE asset (id INTEGER PRIMARY KEY, portable_id TEXT, name TEXT, bpm REAL, key TEXT,
  dj_play_count INTEGER);
CREATE TABLE history_entry (id INTEGER PRIMARY KEY AUTOINCREMENT,
  portable_id TEXT NOT NULL DEFAULT '', name TEXT NOT NULL DEFAULT '',
  artist TEXT NOT NULL DEFAULT '', album TEXT NOT NULL DEFAULT '', genre TEXT NOT NULL DEFAULT '',
  label TEXT NOT NULL DEFAULT '', remixer TEXT NOT NULL DEFAULT '',
  composer TEXT NOT NULL DEFAULT '', comments TEXT NOT NULL DEFAULT '', bpm REAL,
  key TEXT NOT NULL DEFAULT '', length_ms INTEGER, length_sec INTEGER,
  year TEXT NOT NULL DEFAULT '', rating REAL, time_added INTEGER NOT NULL DEFAULT 0,
  session_id INTEGER NOT NULL DEFAULT -1, asset_id INTEGER DEFAULT -1,
  start_time INTEGER NOT NULL, end_time INTEGER DEFAULT -1, played INTEGER NOT NULL DEFAULT 0);
";
/// 架空の Serato の履歴（名前、最初の曲を読み込んだ時刻、DEMO_TRACKS の番号）
const SERATO_DAYS: [(&str, i64, &[usize]); 3] = [
    // 2025-12-20 20:00（日本時間）
    ("2025/12/20", 1_766_228_400, &[0, 1, 2, 3, 4, 5]),
    // 2026-10-03 21:00
    ("2026/10/03", 1_791_028_800, &[3, 5, 7, 1]),
    // 2026-11-28 23:30。日をまたぐ
    ("2026/11/28", 1_795_876_200, &[0, 2, 4, 6, 8, 5, 3, 1]),
];
/// 1 曲を読み込んでから、次の曲を読み込むまで
const SERATO_STEP: i64 = 240;

/// dest に、架空の Serato の DB（master.sqlite。平文、WAL）を作り、書き込む側の接続を開いたまま返す
/// （Serato の起動中と同じく、-wal がある）。接続を閉じると -wal と -shm は消える。
///
/// どの履歴にも、選曲中に 3 秒だけ読み込んだ曲を 1 つずつ入れる（一覧には出ない）。
pub fn build_serato_writer(dest: &Path) -> (PathBuf, Connection) {
    fs::create_dir_all(dest).unwrap_or_else(|_| panic!("フォルダを作る"));
    let path = dest.join("master.sqlite");
    let db = Connection::open(&path).unwrap_or_else(|_| panic!("書き込み用に開く"));
    db.execute_batch("PRAGMA journal_mode=WAL")
        .unwrap_or_else(|_| panic!("WAL"));
    run_sql(&db, SERATO_SCHEMA);
    db.execute_batch("BEGIN")
        .unwrap_or_else(|_| panic!("BEGIN"));
    for (index, (title, _, _, _, _, key, bpm, ..)) in DEMO_TRACKS.iter().enumerate() {
        exec(
            &db,
            "INSERT INTO asset VALUES (?1, ?2, ?3, ?4, ?5, 1)",
            &[
                &(index as i64 + 1),
                &format!("Music/demo-{index:02}.mp3"),
                title,
                bpm,
                key,
            ],
        );
    }
    for (number, (name, start, tracks)) in SERATO_DAYS.iter().enumerate() {
        let session = number as i64 + 1;
        let end = start + SERATO_STEP * tracks.len() as i64;
        exec(
            &db,
            "INSERT INTO history_session VALUES (?1, ?2, ?3, ?4)",
            &[&session, start, &end, name],
        );
        for (order, track) in tracks.iter().enumerate() {
            let loaded = start + SERATO_STEP * order as i64;
            insert_serato_entry(&db, session, *track, loaded, loaded + SERATO_STEP * 2);
        }
        insert_serato_entry(&db, session, 9, start + 100, start + 103);
    }
    db.execute_batch("COMMIT")
        .unwrap_or_else(|_| panic!("COMMIT"));
    (path, db)
}

/// DEMO_TRACKS の曲を、デッキに読み込んだ記録を足す。end が -1 なら、まだ入れ替えていない
pub fn insert_serato_entry(db: &Connection, session: i64, track: usize, start: i64, end: i64) {
    let (title, artist, album, genre, label, key, bpm, length, ..) = DEMO_TRACKS[track];
    exec(
        db,
        "INSERT INTO history_entry (portable_id, name, artist, album, genre, label, bpm, key, \
         length_ms, year, time_added, session_id, asset_id, start_time, end_time, played) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, '2024', 1735689600, ?10, ?11, ?12, ?13, 1)",
        &[
            &format!("Music/demo-{track:02}.mp3"),
            &title,
            &artist,
            &album,
            &genre,
            &label,
            &bpm,
            &key,
            &(length * 1000),
            &session,
            &(track as i64 + 1),
            &start,
            &end,
        ],
    );
}

/// dest に、架空の Serato の DB を作る（終了後と同じく、-wal は無い）
pub fn build_serato(dest: &Path) -> PathBuf {
    let (path, db) = build_serato_writer(dest);
    drop(db);
    path
}

/// 11月1日 00:00:15 に記録。45秒を引くと10月31日の演奏になる。
pub fn build_virtualdj(home: &Path) {
    fs::create_dir_all(home.join("History")).unwrap();
    fs::write(
        home.join("settings.xml"),
        "<settings><other>private-marker</other><historyDelay>45</historyDelay></settings>",
    )
    .unwrap();
    let mut lines = String::new();
    let mut db = String::from("<VirtualDJ_Database>");
    for n in 0..10 {
        let id = n % 9;
        let stamp = 1793458815 + n * 160;
        lines.push_str(&format!("#EXTVDJ:<lastplaytime>{stamp}</lastplaytime><artist>Day & Night</artist><title>星空 {id} (Mix)</title><remix>Mix</remix><songlength>245.5</songlength>\r\nX:\\hidden-folder\\A&B'{id}.mp3\r\n"));
        if n < 9 {
            db.push_str(&format!(r#"<Song FilePath="x:\hidden-folder\A&amp;B&apos;{id}.mp3"><Tags Album="空 &amp; 海" Genre="House" Key="C" Label="Orbit"/><Scan Key="Am" Bpm="0.5"/></Song>"#));
        }
    }
    db.push_str("</VirtualDJ_Database>");
    fs::write(home.join("History/2026-11-01.m3u"), lines).unwrap();
    fs::write(home.join("database.xml"), db).unwrap();
}

/// 2 曲・3 再生。公開フラグが 0 かつ短い再生と、同じ曲を再び掛けた行を含める。
pub fn build_traktor(root: &Path, version: &str, seconds: i64) -> PathBuf {
    let folder = root.join(format!("Traktor {version}"));
    fs::create_dir_all(folder.join("History")).unwrap();
    fs::write(folder.join("Traktor Settings.tsi"),format!(r#"<TraktorSettings><Entry Name="Other" Value="private-marker"/><Entry Name="Transport.PlayedStateDelay" Type="2" Value="{seconds}.000000"></Entry></TraktorSettings>"#)).unwrap();
    let mut nml = String::from(r#"<NML VERSION="20"><COLLECTION>"#);
    for i in 0..2 {
        nml.push_str(&format!(r#"<ENTRY TITLE="Protocol {i}" ARTIST="A &amp; B"><LOCATION DIR="/:hidden-folder/:" VOLUME="X:" FILE="Demo &amp; {i}.mp3"/><ALBUM TITLE="Sky"/><INFO GENRE="House" COMMENT="demo" KEY="Am" PLAYTIME_FLOAT="345.25"/><TEMPO BPM="125.25"/></ENTRY>"#));
    }
    nml.push_str(r#"</COLLECTION><PLAYLISTS><NODE><PLAYLIST TYPE="PROTOCOL">"#);
    let date = 2026 * 65536 + 11 * 256 + 1;
    for (i, time) in [5, 20, 240].iter().enumerate() {
        nml.push_str(&format!(r#"<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="X:/:hidden-folder/:Demo &amp; {}.mp3"/><EXTENDEDDATA EXTENDEDTYPE="HistoryData" DECK="1" STARTDATE="{date}" STARTTIME="{time}" PLAYEDPUBLIC="{}" DURATION="15.5"/></ENTRY>"#,i%2,i%2));
    }
    nml.push_str("</PLAYLIST></NODE></PLAYLISTS></NML>");
    fs::write(
        folder.join("History/history_2026y11m01d_00h10m00s.nml"),
        nml,
    )
    .unwrap();
    folder
}
