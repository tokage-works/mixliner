//! データ一式（bundle.rs が書き出したもの）の data.json を読む。
//!
//! 読むだけで、どこにも書かない。取り込み（userData/library への写し）と一覧は library.rs。
//! 読んだ曲は、rekordbox の DB の代わりに一覧へ出す（mod.rs の Origin::Bundle）。
//! 形は docs/output-formats.md の「データ一式」。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};

use super::bundle::{BUNDLE_DATA_FILE, BUNDLE_FORMAT, BUNDLE_VERSION, OLD_BUNDLE_FORMAT};
use crate::artwork::ArtworkLoader;
use crate::model::{clean_date, PlayedTime, PlayedTimeSource, PlayedTrack, Session};

/// data.json の大きさの上限（64 MiB）。1 か月分で数 MB なので十分に大きい
const MAX_DATA_BYTES: u64 = 64 * 1024 * 1024;
/// 再生時間設定として受ける上限（設定の画面と同じ）
const MAX_PLAYED_TIME_SEC: i64 = 9999;

/// 読み込んだデータ一式
#[derive(Debug)]
pub(super) struct ImportedBundle {
    /// 取り込んだフォルダ（userData/library/<id>。アートワークはこの中から読む）
    pub folder: PathBuf,
    /// フォルダの名前。取り込んだデータの ID で、画面にも出す
    pub name: String,
    /// 書き出したときの再生時間設定。開始時刻はこれで求める（今の PC の設定は使わない）
    pub played: PlayedTime,
    pub dj_name: Option<String>,
    pub exported_at: Option<DateTime<Utc>>,
    /// 書き出した範囲が月なら、その年月（YYYY-MM）
    pub month: Option<String>,
    /// 再生順（created_at、rowid の順）
    pub tracks: Vec<PlayedTrack>,
    /// 曲から作り直した履歴（最後の再生が新しい順）
    pub sessions: Vec<Session>,
}

impl ImportedBundle {
    /// アートワークを読むもの。フォルダの外、jpg と png 以外、2 MiB を超える画像は読まない（DB のときと同じ確認）
    pub fn artwork_loader(&self) -> ArtworkLoader {
        ArtworkLoader::new(Some(self.folder.to_string_lossy().into_owned()))
    }
}

/// get_status の bundle。フォルダのパスは出さない（名前だけ）
pub(super) fn status_json(bundle: &ImportedBundle) -> Value {
    json!({
        "id": bundle.name,
        "name": bundle.name,
        "count": bundle.tracks.len(),
        "djName": bundle.dj_name,
        "exportedAtMs": bundle.exported_at.map(|at| at.timestamp_millis()),
    })
}

/// フォルダの data.json を読む。失敗の理由は画面に出す reason
pub(super) fn read_bundle(folder: &Path) -> Result<ImportedBundle, &'static str> {
    let text = read_data_text(folder)?;
    Ok(bundle_from(folder, parse_bundle(&text)?))
}

/// フォルダの data.json の中身（UTF-8、64 MiB まで）。失敗の理由は画面に出す reason
pub(super) fn read_data_text(folder: &Path) -> Result<String, &'static str> {
    match read_limited(&folder.join(BUNDLE_DATA_FILE)) {
        Ok(Some(text)) => Ok(text),
        Ok(None) => Err("bundle_too_large"),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Err("bundle_missing"),
        Err(err) if err.kind() == io::ErrorKind::InvalidData => Err("bundle_invalid"),
        Err(_) => Err("bundle_unreadable"),
    }
}

/// 読んだ中身と、そのフォルダから ImportedBundle を作る
pub(super) fn bundle_from(folder: &Path, parsed: ParsedBundle) -> ImportedBundle {
    let name = folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| folder.to_string_lossy().into_owned());
    ImportedBundle {
        folder: folder.to_path_buf(),
        name,
        played: parsed.played,
        dj_name: parsed.dj_name,
        exported_at: parsed.exported_at,
        month: parsed.month,
        tracks: parsed.tracks,
        sessions: parsed.sessions,
    }
}

/// UTF-8 のテキストとして読む。上限を超えたら None。UTF-8 でなければ InvalidData
fn read_limited(path: &Path) -> io::Result<Option<String>> {
    let file = fs::File::open(path)?;
    let mut data = Vec::new();
    file.take(MAX_DATA_BYTES + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_DATA_BYTES {
        return Ok(None);
    }
    String::from_utf8(data)
        .map(Some)
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
}

/// data.json の中身から読んだもの（フォルダに関わらない部分）
#[derive(Debug)]
pub(super) struct ParsedBundle {
    pub played: PlayedTime,
    pub dj_name: Option<String>,
    pub exported_at: Option<DateTime<Utc>>,
    pub month: Option<String>,
    pub tracks: Vec<PlayedTrack>,
    pub sessions: Vec<Session>,
    pub skipped: usize,
}

/// data.json の中身を読む。
///
/// `format` が違う、`format_version` が新しい、`meta.played_time_sec` か `tracks` が無いときは失敗する。
/// 曲は、ID と時刻が読めるものだけを取る。ほかの項目は、型が違えば「無い」とみなす。
pub(super) fn parse_bundle(text: &str) -> Result<ParsedBundle, &'static str> {
    let root: Value = serde_json::from_str(text).map_err(|_| "bundle_invalid")?;
    let root = root.as_object().ok_or("bundle_invalid")?;
    let format = root.get("format").and_then(Value::as_str);
    if !matches!(format, Some(BUNDLE_FORMAT | OLD_BUNDLE_FORMAT)) {
        return Err("bundle_invalid");
    }
    let version = root
        .get("format_version")
        .and_then(Value::as_i64)
        .ok_or("bundle_invalid")?;
    if version > BUNDLE_VERSION {
        return Err("bundle_too_new");
    }
    if version < 1 {
        return Err("bundle_invalid");
    }
    let meta = root
        .get("meta")
        .and_then(Value::as_object)
        .ok_or("bundle_invalid")?;
    let seconds = meta
        .get("played_time_sec")
        .and_then(Value::as_i64)
        .filter(|seconds| (0..=MAX_PLAYED_TIME_SEC).contains(seconds))
        .ok_or("bundle_invalid")?;
    let source = match meta.get("played_time_source").and_then(Value::as_str) {
        Some("settings_file") => PlayedTimeSource::SettingsFile,
        Some("manual") => PlayedTimeSource::Manual,
        Some("traktor_settings") => PlayedTimeSource::Traktor,
        Some("traktor_default") => PlayedTimeSource::TraktorDefault,
        Some("traktor_manual") => PlayedTimeSource::TraktorManual,
        Some("virtualdj_settings") => PlayedTimeSource::VirtualDj,
        Some("virtualdj_default") => PlayedTimeSource::VirtualDjDefault,
        Some("virtualdj_manual") => PlayedTimeSource::VirtualDjManual,
        Some("serato_load") => PlayedTimeSource::SeratoLoad,
        _ => PlayedTimeSource::Fallback,
    };
    let played = PlayedTime { seconds, source };
    let dj_name = text_of(meta, "dj_name");
    let exported_at = meta
        .get("exported_at_utc")
        .and_then(Value::as_str)
        .and_then(parse_utc);
    let month = meta
        .get("scope")
        .and_then(Value::as_object)
        .filter(|scope| scope.get("kind").and_then(Value::as_str) == Some("month"))
        .and_then(|scope| scope.get("month").and_then(Value::as_str))
        .filter(|month| is_month(month))
        .map(str::to_string);

    let rows = root
        .get("tracks")
        .and_then(Value::as_array)
        .ok_or("bundle_invalid")?;
    let mut seen: HashSet<String> = HashSet::with_capacity(rows.len());
    let mut tracks = Vec::with_capacity(rows.len());
    let mut skipped = 0;
    for row in rows {
        match row.as_object().and_then(track_of) {
            Some(track) if seen.insert(track.song_history_id.clone()) => tracks.push(track),
            _ => skipped += 1,
        }
    }
    if tracks.is_empty() {
        return Err("no_tracks");
    }
    // 一覧と同じ並び（history.rs と同じ (created_at, rowid)）。安定ソート
    tracks.sort_by_key(|track| (track.created_at_utc, track.rowid));

    let names: HashMap<String, String> = root
        .get("sessions")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_object)
                .filter_map(|item| Some((text_of(item, "history_id")?, text_of(item, "name")?)))
                .collect()
        })
        .unwrap_or_default();
    let sessions = sessions_of(&tracks, &names);
    Ok(ParsedBundle {
        played,
        dj_name,
        exported_at,
        month,
        tracks,
        sessions,
        skipped,
    })
}

/// `2026-11-01T03:27:19.630Z` の形（bundle.rs の format_utc）。時差つきの RFC 3339 も受ける
fn parse_utc(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|value| value.with_timezone(&Utc))
}

fn is_month(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 7
        && bytes[4] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || byte.is_ascii_digit())
}

/// 空でない文字列。それ以外は None
fn text_of(map: &Map<String, Value>, key: &str) -> Option<String> {
    map.get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn int_of(map: &Map<String, Value>, key: &str) -> Option<i64> {
    map.get(key).and_then(Value::as_i64)
}

fn number_of(map: &Map<String, Value>, key: &str) -> Option<f64> {
    map.get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
}

fn texts_of(map: &Map<String, Value>, key: &str) -> Vec<String> {
    map.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// data.json の 1 曲（bundle.rs の bundle_track_json の逆）。ID か時刻が読めなければ None
fn track_of(row: &Map<String, Value>) -> Option<PlayedTrack> {
    let id = text_of(row, "song_history_id")?;
    let created_at = row
        .get("created_at_utc")
        .and_then(Value::as_str)
        .and_then(parse_utc)?;
    let mut track = PlayedTrack::minimal(&id, created_at);
    track.rowid = int_of(row, "rowid").unwrap_or(0);
    track.history_id = text_of(row, "history_id");
    track.track_no = int_of(row, "track_no");
    track.content_id = text_of(row, "content_id");
    track.title = text_of(row, "title");
    track.artist = text_of(row, "artist");
    track.album = text_of(row, "album");
    track.genre = text_of(row, "genre");
    track.label = text_of(row, "label");
    track.key = text_of(row, "key");
    track.bpm = number_of(row, "bpm");
    track.length_seconds = number_of(row, "length_seconds");
    // 整数で書かれていれば整数のまま書き出す（bundle.rs と JSON の出力と同じ）
    track.length_is_integer = row
        .get("length_seconds")
        .is_some_and(|value| value.is_i64() || value.is_u64());
    track.spotify_track_id = text_of(row, "spotify_track_id");
    track.encrypted_fields = texts_of(row, "encrypted_fields");
    // フォルダからの相対パス。読むときに ArtworkLoader がフォルダの中にあることを確かめる
    track.image_path = text_of(row, "artwork");
    track.rating = int_of(row, "rating").filter(|rating| (0..=5).contains(rating));
    track.comment = text_of(row, "comment");
    track.release_year = int_of(row, "release_year");
    track.play_count = int_of(row, "play_count");
    track.date_added = text_of(row, "date_added").as_deref().and_then(clean_date);
    track.remixer = text_of(row, "remixer");
    track.composer = text_of(row, "composer");
    track.original_artist = text_of(row, "original_artist");
    track.my_tags = texts_of(row, "my_tags");
    Some(track)
}

/// 曲（再生順）から履歴のまとまりを作る。並びは history.rs の list_sessions と同じ（最後の再生が新しい順、
/// 同時刻は出てきた順）。曲数は読み込んだ曲だけを数える
pub(super) fn sessions_of(tracks: &[PlayedTrack], names: &HashMap<String, String>) -> Vec<Session> {
    let mut sessions: Vec<Session> = Vec::new();
    let mut index: HashMap<Option<String>, usize> = HashMap::new();
    for track in tracks {
        let key = track.history_id.clone();
        match index.get(&key) {
            Some(&at) => {
                let session = &mut sessions[at];
                session.track_count += 1;
                session.first_utc = session.first_utc.min(track.created_at_utc);
                session.last_utc = session.last_utc.max(track.created_at_utc);
            }
            None => {
                index.insert(key.clone(), sessions.len());
                sessions.push(Session {
                    name: key.as_ref().and_then(|id| names.get(id).cloned()),
                    history_id: key,
                    track_count: 1,
                    first_utc: track.created_at_utc,
                    last_utc: track.created_at_utc,
                });
            }
        }
    }
    sessions.sort_by_key(|session| std::cmp::Reverse(session.last_utc));
    sessions
}
