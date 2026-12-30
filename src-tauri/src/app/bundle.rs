//! 履歴のデータ一式を、1 つのフォルダに書き出す。
//!
//! 別の PC で読み込んでセトリを作り直せるように、DB から読めた項目をすべてと、アートワークの画像を入れる。
//! 形は docs/output-formats.md の「データ一式」。書くのは、選ばれたフォルダの中に新しく作るフォルダだけ。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{fail, Application, Origin, TrackQuery, WindowKind, TOOL_VERSION};
use crate::artwork::ArtworkLoader;
use crate::json_file::write_file_atomic;
use crate::logs;
use crate::model::{PlayedTime, PlayedTrack, Session};
use crate::sync::lock;
use crate::timing::{format_utc, start_time, to_local};

/// data.json の `format`。読み込む側はこれと `format_version` で見分ける
pub const BUNDLE_FORMAT: &str = "mixliner-data";
/// 前の名前（rekordbox Setlist Recorder）で書き出したものの `format`。読むだけで、書かない
pub const OLD_BUNDLE_FORMAT: &str = "rekordbox-setlist-recorder-data";
/// 既存のキーの意味を変えたら上げる（キーを足すだけなら上げない）
pub const BUNDLE_VERSION: i64 = 1;
/// フォルダの中の、曲の一覧のファイル
pub const BUNDLE_DATA_FILE: &str = "data.json";
/// フォルダの中の、アートワークのフォルダ
pub const BUNDLE_ARTWORK_DIR: &str = "artwork";

/// フォルダを選ぶダイアログの見出し
const DIALOG_TITLE: &str = "書き出し先のフォルダを選ぶ（この中に新しいフォルダを作ります）";
/// 作るフォルダの名前の頭
const FOLDER_PREFIX: &str = "mixliner-data_";
/// 同じ名前のフォルダがあるときに付ける番号の上限
const FOLDER_TRIES: u32 = 1000;

/// 書き出す範囲（data.json の meta.scope と、フォルダの名前になる）
enum Scope {
    Month(String),
    Session(Option<String>),
}

/// 空文字は「ない」とみなす（履歴プレイリストのない行）
fn history_id_of(track: &PlayedTrack) -> Option<&str> {
    track.history_id.as_deref().filter(|id| !id.is_empty())
}

/// 1 曲の全項目。`artwork` はフォルダからの相対パス（`artwork/<名前>`）、なければ null。
pub fn bundle_track_json(track: &PlayedTrack, played: PlayedTime, artwork: Option<&str>) -> Value {
    let length = match track.length_seconds {
        None => Value::Null,
        // DB の値が整数なら整数のまま書く（JSON の出力と同じ）
        Some(seconds) if track.length_is_integer => json!(seconds as i64),
        Some(seconds) => json!(seconds),
    };
    json!({
        "song_history_id": track.song_history_id,
        "rowid": track.rowid,
        "history_id": track.history_id,
        "track_no": track.track_no,
        "content_id": track.content_id,
        "created_at_utc": format_utc(track.created_at_utc),
        "start_utc": format_utc(start_time(track.created_at_utc, played.seconds)),
        "title": track.title,
        "artist": track.artist,
        "album": track.album,
        "genre": track.genre,
        "label": track.label,
        "key": track.key,
        "bpm": track.bpm,
        "length_seconds": length,
        "spotify_track_id": track.spotify_track_id,
        "encrypted_fields": track.encrypted_fields,
        "rating": track.rating,
        "comment": track.comment,
        "release_year": track.release_year,
        "play_count": track.play_count,
        "date_added": track.date_added,
        "remixer": track.remixer,
        "composer": track.composer,
        "original_artist": track.original_artist,
        "my_tags": track.my_tags,
        "artwork": artwork,
    })
}

fn bundle_session_json(session: &Session) -> Value {
    json!({
        "history_id": session.history_id,
        "name": session.name,
        // 履歴プレイリスト全体の値（月で書き出したときは、月の外の曲も数える）
        "track_count": session.track_count,
        "first_created_at_utc": format_utc(session.first_utc),
        "last_created_at_utc": format_utc(session.last_utc),
    })
}

/// 画像の中身から決める名前（SHA-256 の先頭 16 バイトの 16 進）。同じ画像は 1 つのファイルになる
fn artwork_name(data: &[u8], extension: &str) -> String {
    let digest = Sha256::digest(data);
    let hex: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("{hex}.{extension}")
}

/// parent の中に、まだ無い名前のフォルダを作る。同じ名前があれば `_2`、`_3`…を付ける。
pub(super) fn create_fresh_dir(parent: &Path, base: &str) -> io::Result<PathBuf> {
    for name in folder_names(base) {
        let path = parent.join(name);
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

/// 新しく作るフォルダの名前の候補（base、base_2、base_3…）
pub(super) fn folder_names(base: &str) -> impl Iterator<Item = String> + '_ {
    (1..=FOLDER_TRIES).map(move |number| {
        if number == 1 {
            base.to_string()
        } else {
            format!("{base}_{number}")
        }
    })
}

/// 書き出した結果
struct Written {
    artwork_count: usize,
    /// アートワークがあるはずなのに読めなかった曲の数
    unreadable: usize,
}

struct BundleInput<'a> {
    tracks: &'a [PlayedTrack],
    sessions: &'a [Session],
    played: PlayedTime,
    zone: &'a str,
    dj_name: &'a str,
    scope: Value,
    exported_at: DateTime<Utc>,
}

/// folder（空のフォルダ）に、アートワークと data.json を書く。data.json は最後に書く
/// （途中で失敗したフォルダには data.json が無い）。
fn write_bundle(
    folder: &Path,
    input: &BundleInput,
    artwork: &ArtworkLoader,
) -> io::Result<Written> {
    let artwork_dir = folder.join(BUNDLE_ARTWORK_DIR);
    // image_path -> フォルダからの相対パス（読めなかったものは None）
    let mut placed: HashMap<&str, Option<String>> = HashMap::new();
    let mut names: HashSet<String> = HashSet::new();
    let mut unreadable = 0;
    let mut rows = Vec::with_capacity(input.tracks.len());
    for track in input.tracks {
        let relative = match track.image_path.as_deref().filter(|path| !path.is_empty()) {
            None => None,
            Some(image_path) => {
                if !placed.contains_key(image_path) {
                    let entry = match artwork.bytes(Some(image_path)) {
                        None => None,
                        Some((data, extension)) => {
                            let name = artwork_name(&data, extension);
                            if names.is_empty() {
                                fs::create_dir(&artwork_dir)?;
                            }
                            if names.insert(name.clone()) {
                                write_file_atomic(artwork_dir.join(&name), &data)?;
                            }
                            Some(format!("{BUNDLE_ARTWORK_DIR}/{name}"))
                        }
                    };
                    placed.insert(image_path, entry);
                }
                let entry = placed.get(image_path).cloned().flatten();
                if entry.is_none() {
                    unreadable += 1;
                }
                entry
            }
        };
        rows.push(bundle_track_json(track, input.played, relative.as_deref()));
    }
    let data = json!({
        "format": BUNDLE_FORMAT,
        "format_version": BUNDLE_VERSION,
        "meta": {
            "tool": "mixliner",
            "tool_version": TOOL_VERSION,
            "exported_at_utc": format_utc(input.exported_at),
            "time_zone": input.zone,
            "played_time_sec": input.played.seconds,
            "played_time_source": input.played.source.as_str(),
            "start_formula": "created_at - played_time",
            "dj_name": if input.dj_name.is_empty() { Value::Null } else { json!(input.dj_name) },
            "scope": input.scope,
        },
        "sessions": input.sessions.iter().map(bundle_session_json).collect::<Vec<_>>(),
        "tracks": rows,
    });
    let mut text = serde_json::to_string_pretty(&data).map_err(io::Error::other)?;
    text.push('\n');
    write_file_atomic(folder.join(BUNDLE_DATA_FILE), text)?;
    Ok(Written {
        artwork_count: names.len(),
        unreadable,
    })
}

impl Application {
    /// 左の一覧の 1 項目（月のすべて、または 1 つの履歴）の全曲を、選んだフォルダの中の新しいフォルダへ書き出す。
    /// query は list_tracks と同じ形（kind は month か session）。読み込んだデータを出しているときは、そこから書き出す。
    pub fn export_bundle(&self, query: &Value) -> Value {
        match self.export_bundle_impl(query) {
            Ok(value) => value,
            Err(reason) => fail(reason),
        }
    }

    fn export_bundle_impl(&self, query: &Value) -> Result<Value, &'static str> {
        let query = query.as_object().ok_or("bad_request")?;
        let settings = self.settings();
        let zone = settings.display_time_zone.as_str();
        let view = self.view();
        let played = self.played_for(&view, &settings);
        let wanted = self.track_query(query, &settings, played)?;
        // track_query が中身を確かめている
        let scope = match query.get("kind").and_then(Value::as_str) {
            Some("month") => Scope::Month(
                query
                    .get("month")
                    .and_then(Value::as_str)
                    .ok_or("bad_range")?
                    .to_string(),
            ),
            Some("session") => match &wanted {
                TrackQuery::Session(history_id) => Scope::Session(history_id.clone()),
                TrackQuery::Range(..) | TrackQuery::Plays(..) => return Err("bad_request"),
            },
            _ => return Err("bad_request"),
        };
        let (tracks, sessions) = self.read_tracks_and_sessions(&view, &wanted)?;
        let first = tracks.first().ok_or("no_tracks")?;
        // 書き出す曲が入っている履歴だけを残す
        let used: HashSet<Option<&str>> = tracks.iter().map(history_id_of).collect();
        let sessions: Vec<Session> = sessions
            .into_iter()
            .filter(|session| used.contains(&session.history_id.as_deref()))
            .collect();
        let (label, scope_json) = match &scope {
            Scope::Month(month) => (month.clone(), json!({"kind": "month", "month": month})),
            Scope::Session(history_id) => {
                let start = to_local(start_time(first.created_at_utc, played.seconds), zone);
                let name = sessions
                    .iter()
                    .find(|session| session.history_id == *history_id)
                    .and_then(|session| session.name.clone());
                (
                    start.format("%Y-%m-%d_%H%M").to_string(),
                    json!({"kind": "session", "history_id": history_id, "name": name}),
                )
            }
        };

        let directory = lock(&self.state).last_save_dir.clone();
        let parent = self
            .host
            .ask_folder(WindowKind::Main, &directory, DIALOG_TITLE)
            .filter(|path| !path.is_empty())
            .ok_or("cancelled")?;
        let folder = match create_fresh_dir(Path::new(&parent), &format!("{FOLDER_PREFIX}{label}"))
        {
            Ok(folder) => folder,
            Err(_) => {
                logs::failure("bundle.folder", Some("OSError"));
                return Err("write_failed");
            }
        };
        let input = BundleInput {
            tracks: &tracks,
            sessions: &sessions,
            played,
            zone,
            // 読み込んだデータは、書き出したときの DJ 名を引き継ぐ
            dj_name: match &view {
                Origin::Bundle(bundle) => bundle.dj_name.as_deref().unwrap_or(&settings.dj_name),
                Origin::Db | Origin::Serato | Origin::VirtualDj | Origin::Traktor(_) => {
                    &settings.dj_name
                }
            },
            scope: scope_json,
            exported_at: Utc::now(),
        };
        let written = match write_bundle(&folder, &input, &self.artwork_for(&view)) {
            Ok(written) => written,
            Err(_) => {
                logs::failure("bundle.write", Some("OSError"));
                // 今ここで作ったフォルダなので、途中までのものを消す
                let _ = fs::remove_dir_all(&folder);
                return Err("write_failed");
            }
        };
        lock(&self.state).last_save_dir = parent;
        let mut warnings: Vec<_> = played.warning().into_iter().collect();
        if written.unreadable > 0 {
            warnings.push(format!(
                "アートワークを読めなかった曲が {} 曲あります（画像なしで書き出しました）。",
                written.unreadable
            ));
        }
        Ok(json!({
            "ok": true,
            "path": folder.to_string_lossy(),
            "count": tracks.len(),
            "artworkCount": written.artwork_count,
            "warnings": warnings,
        }))
    }
}
