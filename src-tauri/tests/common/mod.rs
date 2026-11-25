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
  OrgArtistID VARCHAR(255));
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
        .prefix("rsr-golden-")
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
        .prefix("rsr-mini-")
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
