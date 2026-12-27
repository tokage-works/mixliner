"""基準データ用の固定された架空の DB。曲データはすべて架空のもの。

history と export の試験、および開発用の入力一式に使う。
"""

from __future__ import annotations

import base64
import secrets
import shutil
import tempfile
from pathlib import Path

import sqlcipher3

SPOTIFY_ID = "7gDB5zDY7IxNmRfrJ9KR8J"

# 1x1 の単色 PNG
PNG_1X1 = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4/5/hPwAG/gL+7mYGkgAAAABJRU5ErkJggg=="
)

SCHEMA = """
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
"""

ENCRYPTED = "$A7:v1:AAAAAAAAAAAAAAAAAAAAAA==:AAAAAAAA"
ARTWORK = "/PIONEER/Artwork/fix/artwork.png"

# ID, FolderPath, Title, Artist, Album, Genre, Label, Key, BPM, Length, ImagePath, ReleaseDate,
# Rating, BigNumber, Waveform
CONTENT: list[tuple[object, ...]] = [
    (
        "1000",
        "C:/fixture/track-0.mp3",
        "夜明けのプラットフォーム (Extended Mix)",
        "フィクスチャ楽団",
        "テスト盤 Vol.1",
        "Techno",
        "Sample Label",
        "8A",
        13200,
        372,
        ARTWORK,
        "2020-01-02",
        1.0,
        9007199254740991,
        b"\x00\x01\x02",
    ),
    (
        "1001",
        "C:/fixture/track-1.mp3",
        "Fixture Track With A Very Long Title (Original Mix)",
        "Placeholder Unit feat. 架空シンガー",
        "Long Names EP",
        "Progressive House",
        None,
        "Em",
        12450,
        415,
        ARTWORK,
        None,
        1.5,
        0,
        None,
    ),
    (
        "1002",
        "C:/fixture/track-2.mp3",
        "",
        "NoArt",
        None,
        None,
        None,
        "10B",
        0,
        0,
        None,
        "",
        None,
        None,
        b"",
    ),
    (
        "1003",
        f"spotify:track:{SPOTIFY_ID}",
        ENCRYPTED,
        ENCRYPTED,
        ENCRYPTED,
        None,
        None,
        None,
        0,
        236,
        None,
        ENCRYPTED,
        None,
        None,
        None,
    ),
    (
        "1004",
        "spotify:track:short",
        ENCRYPTED,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        "/PIONEER/Artwork/fix/missing.png",
        None,
        None,
        None,
        None,
    ),
    (
        "1005",
        "C:/fixture/track-5.mp3",
        "Bassline Test Pattern",
        "Sample Crew",
        "テスト盤 Vol.2",
        "Drum & Bass",
        "Sample Label",
        "2B",
        17400,
        288,
        "/../../outside.png",
        None,
        1e16,
        -5,
        None,
    ),
]

# djmdHistory：ID, Name, Attribute（1 = フォルダ、0 = 履歴プレイリスト）, ParentID
HISTORY_TREE: list[tuple[str, str, int, str]] = [
    ("h-2026", "2026", 1, "root"),
    ("h-10", "10", 1, "h-2026"),
    ("h-1031", "31", 0, "h-10"),
    ("h-11", "11", 1, "h-2026"),
    ("h-1101", "01", 0, "h-11"),
]
DAY1 = "h-1031"
DAY2 = "h-1101"
# djmdHistory にない HistoryID
UNKNOWN_HISTORY = "h-missing"

# ID, ContentID, rb_local_deleted, created_at（DAY1。古い順）
HISTORY: list[tuple[str, str | None, int | None, str]] = [
    ("hist-01", "1001", 0, "2026-10-31 15:00:00.000 +00:00"),
    ("hist-02", "1002", None, "2026-10-31 15:05:00.000 +00:00"),
    ("hist-03", "1000", 1, "2026-10-31 15:10:00.000 +00:00"),
    ("hist-04", "1003", 0, "2026-10-31 15:15:00.000 +00:00"),
    ("hist-05", "1004", 0, "2026-10-31 15:20:00.000 +00:00"),
    ("hist-06", "no-such-content", 0, "2026-10-31 15:25:00.000 +00:00"),
    ("hist-07", None, 0, "2026-10-31 15:30:00.000 +00:00"),
    ("hist-08", "1005", 0, "2026-10-31 15:35:00.000 +00:00"),
    ("hist-09", "1006", 0, "2026-10-31 15:37:00.000 +00:00"),
    ("hist-10", "1000", 0, "2026-10-31 15:40:00.000 +00:00"),
]

# 追加の項目（djmdContent の ID -> 値）。架空の名前のみ
# Commnt, ReleaseYear, DJPlayCount, Remixer, Composer, OrgArtist
EXTRA: dict[str, tuple[str | None, int | None, int | None, str | None, str | None, str | None]] = {
    "1000": ("  開幕の曲\n2行目  ", 2020, 12, "Fixture Remixer", "架空作曲家", None),
    "1001": ("   ", 0, 0, None, None, "Original Placeholder"),
    "1005": (None, 2019, 3, None, "架空作曲家", None),
}

# djmdMyTag：ID, Seq, Name, Attribute（1 = グループ）, ParentID, rb_local_deleted
# グループは Energy（Seq 1）が Mood（Seq 2）より先
MYTAGS: list[tuple[str, int, str, int, str, int]] = [
    ("mt-mood", 2, "Mood", 1, "root", 0),
    ("mt-energy", 1, "Energy", 1, "root", 0),
    ("mt-dark", 1, "Dark", 0, "mt-mood", 0),
    ("mt-happy", 2, "Happy", 0, "mt-mood", 0),
    ("mt-removed", 3, "Removed", 0, "mt-mood", 1),
    ("mt-empty", 4, "", 0, "mt-mood", 0),
    ("mt-warmup", 1, "Warm-up", 0, "mt-energy", 0),
    ("mt-peak", 2, "Peak", 0, "mt-energy", 0),
    # 別のグループにある同じ名前
    ("mt-dark2", 3, "Dark", 0, "mt-energy", 0),
]
# djmdSongMyTag：ID, MyTagID, ContentID, rb_local_deleted
SONG_MYTAGS: list[tuple[str, str, str, int]] = [
    ("smt-01", "mt-happy", "1000", 0),
    ("smt-02", "mt-peak", "1000", 0),
    ("smt-03", "mt-dark", "1000", 0),
    ("smt-04", "mt-dark2", "1000", 0),
    # 削除済みの紐付け、削除済みのタグ
    ("smt-05", "mt-warmup", "1000", 1),
    ("smt-06", "mt-removed", "1000", 0),
    ("smt-07", "mt-happy", "1001", 0),
    ("smt-08", "mt-empty", "1001", 0),
    ("smt-09", "mt-peak", "1001", 1),
]

# 2 つ目のセッション（DAY2）。追加した順（rowid）と created_at の順が食い違う行を含む。
# ID, ContentID, created_at（追加順）
HISTORY2: list[tuple[str, str | None, str]] = [
    ("hist2-01", "1000", "2026-11-01 03:00:00.000 +00:00"),
    ("hist2-02", "1001", "2026-11-01 03:10:00.250 +00:00"),
    # 後から追加したのに created_at は hist2-02 より前
    ("hist2-03", "1005", "2026-11-01 03:05:00.000 +00:00"),
    ("hist2-04", "1000", "2026-11-01 03:20:00.000 +00:00"),
]
# HistoryID が NULL の行 / djmdHistory にない HistoryID の行
ORPHAN = ("hist-orphan", "1005", "2026-11-01 04:00:00.000 +00:00")
UNKNOWN = ("hist-unknown", "1001", "2026-11-01 05:00:00.000 +00:00")


def _put_name(db: sqlcipher3.Connection, table: str, column: str, value: object) -> str | None:
    if value is None:
        return None
    row_id = f"{table}-{value}"
    db.execute(f"INSERT OR IGNORE INTO {table} (ID, {column}) VALUES (?, ?)", (row_id, value))
    return row_id


def build_writer(db_path: Path, db_key: str | None = None) -> sqlcipher3.Connection:
    """固定の内容を書き込んだ接続を返す。開いたままにすると -wal が残る。"""
    db = sqlcipher3.connect(str(db_path), isolation_level=None)
    if db_key is not None:
        db.execute(f"PRAGMA key = '{db_key}'")
    db.execute("PRAGMA journal_mode=WAL")
    db.execute("PRAGMA wal_autocheckpoint=0")
    db.executescript(SCHEMA)
    db.execute("BEGIN")
    for row in CONTENT:
        (
            cid,
            folder,
            title,
            artist,
            album,
            genre,
            label,
            key,
            bpm,
            length,
            image,
            rel,
            rating,
            big,
            wave,
        ) = row
        db.execute(
            "INSERT INTO djmdContent (ID, FolderPath, Title, ArtistID, AlbumID, GenreID, LabelID, "
            "KeyID, BPM, Length, ImagePath, ReleaseDate, Rating, BigNumber, Waveform) "
            "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            (
                cid,
                folder,
                title,
                _put_name(db, "djmdArtist", "Name", artist),
                _put_name(db, "djmdAlbum", "Name", album),
                _put_name(db, "djmdGenre", "Name", genre),
                _put_name(db, "djmdLabel", "Name", label),
                _put_name(db, "djmdKey", "ScaleName", key),
                bpm,
                length,
                image,
                rel,
                rating,
                big,
                wave,
            ),
        )
    for cid, (comment, year, plays, remixer, composer, org) in EXTRA.items():
        db.execute(
            "UPDATE djmdContent SET Commnt = ?, ReleaseYear = ?, DJPlayCount = ?, RemixerID = ?, "
            "ComposerID = ?, OrgArtistID = ? WHERE ID = ?",
            (
                comment,
                year,
                plays,
                _put_name(db, "djmdArtist", "Name", remixer),
                _put_name(db, "djmdArtist", "Name", composer),
                _put_name(db, "djmdArtist", "Name", org),
                cid,
            ),
        )
    db.executemany(
        "INSERT INTO djmdMyTag (ID, Seq, Name, Attribute, ParentID, rb_local_deleted) "
        "VALUES (?, ?, ?, ?, ?, ?)",
        MYTAGS,
    )
    db.executemany(
        "INSERT INTO djmdSongMyTag (ID, MyTagID, ContentID, rb_local_deleted) VALUES (?, ?, ?, ?)",
        SONG_MYTAGS,
    )
    # 不正な UTF-8 を含む曲名
    db.execute("INSERT INTO djmdContent (ID, Title) VALUES ('1006', CAST(x'41e3ff42' AS TEXT))")
    for seq, (tid, name, attribute, parent) in enumerate(HISTORY_TREE, start=1):
        db.execute(
            "INSERT INTO djmdHistory (ID, Seq, Name, Attribute, ParentID, DateCreated, "
            "rb_local_deleted, created_at, updated_at) VALUES (?, ?, ?, ?, ?, '2026-10-31', 0, "
            "'2026-10-31 00:00:00.000 +00:00', '2026-10-31 00:00:00.000 +00:00')",
            (tid, seq, name, attribute, parent),
        )
    sql = (
        "INSERT INTO djmdSongHistory (ID, HistoryID, ContentID, TrackNo, rb_local_deleted, "
        "created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)"
    )
    for track_no, (hid, content_id, deleted, created) in enumerate(HISTORY, start=1):
        db.execute(sql, (hid, DAY1, content_id, track_no, deleted, created, created))
    for track_no, (hid, content_id, created) in enumerate(HISTORY2, start=1):
        db.execute(sql, (hid, DAY2, content_id, track_no, 0, created, created))
    for history_id, (hid, content_id, created) in ((None, ORPHAN), (UNKNOWN_HISTORY, UNKNOWN)):
        db.execute(sql, (hid, history_id, content_id, 1, 0, created, created))
    db.execute("COMMIT")
    return db


def build_fixture(dest: Path, key: str | None = None) -> Path:
    """dest に master.db、-wal、share を作る。書き込み接続は残さない。key を渡すと暗号化する。"""
    dest.mkdir(parents=True, exist_ok=True)
    art_dir = dest / "share" / "PIONEER" / "Artwork" / "fix"
    art_dir.mkdir(parents=True, exist_ok=True)
    (art_dir / "artwork.png").write_bytes(PNG_1X1)
    (dest / "outside.png").write_bytes(PNG_1X1)
    with tempfile.TemporaryDirectory(prefix="mixliner-golden-") as work:
        source = Path(work) / "master.db"
        writer = build_writer(source, key)
        try:
            shutil.copyfile(source, dest / "master.db")
            shutil.copyfile(source.with_name("master.db-wal"), dest / "master.db-wal")
        finally:
            writer.close()
    return dest / "master.db"


def write_pioneer(app_data: Path) -> None:
    """履歴への反映時間の設定を置く。"""
    settings_dir = app_data / "Pioneer" / "rekordbox6"
    settings_dir.mkdir(parents=True, exist_ok=True)
    (settings_dir / "rekordbox3.settings").write_text(
        '<PROPERTIES>\n  <VALUE name="playedTime" val="15"/>\n</PROPERTIES>\n', encoding="utf-8"
    )


def main() -> None:
    """固定の入力一式を作るコマンド。

    使い方：golden_fixture.py <作業フォルダ> [--key-file <鍵の保存先>]
    --key-file があれば、ランダムな鍵を作ってそのファイルに書き、その鍵で DB を暗号化する。
    """
    import sys

    args = sys.argv[1:]
    key: str | None = None
    if "--key-file" in args:
        position = args.index("--key-file")
        key_file = Path(args[position + 1])
        del args[position : position + 2]
        key = secrets.token_hex(32)
        key_file.write_text(key, encoding="utf-8")
    root = Path(args[0])
    write_pioneer(root / "appdata")
    build_fixture(root / "fixture", key)


if __name__ == "__main__":
    main()
