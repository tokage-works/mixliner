//! ファイルで残る履歴の読み取り。曲の場所は照合用のハッシュに変えてから保持する。
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::File;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use chrono::DateTime;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::cache_db::{file_id, CacheDb, Entry, Key, Kind};
use crate::model::PlayedTrack;
use crate::shell::open_history_file;

pub type Input = BufReader<File>;
pub type Stamp = (SystemTime, u64);

pub fn stamp(path: &Path) -> Option<Stamp> {
    let meta = path.metadata().ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

pub fn input(path: &Path) -> io::Result<Input> {
    Ok(BufReader::with_capacity(65536, open_history_file(path)?))
}

pub fn track_id(prefix: &str, path: &str) -> String {
    let hash = Sha256::digest(path.to_lowercase().as_bytes());
    format!(
        "{prefix}:{:x}",
        u128::from_be_bytes(hash[..16].try_into().unwrap())
    )
}

pub fn number(text: &str) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.)
}

pub fn attribute(tag: &BytesStart<'_>, key: &str) -> Option<String> {
    exact_attribute(tag, key).map(|value| value.trim().to_string())
}

/// 前後の空白を残す。空白で始まるファイル名もあるので、分けて書かれた曲の場所をつなぐときに使う。
pub fn exact_attribute(tag: &BytesStart<'_>, key: &str) -> Option<String> {
    let a = tag.try_get_attribute(key).ok()??;
    let value = quick_xml::escape::unescape(&a.value).ok()?;
    (!value.trim().is_empty()).then(|| value.into_owned())
}

/// 設定の本文や XML のエラー文字列は外に出さない。外部実体は使わない。
pub fn xml(input: Input, mut visit: impl FnMut(Event<'_>) -> bool) -> Option<()> {
    let mut reader = Reader::from_reader(input);
    let mut buf = Vec::new();
    let mut depth = 0usize;
    let mut root = false;
    loop {
        let event = reader.read_event_into(&mut buf).ok()?;
        match &event {
            Event::Eof => return (root && depth == 0).then_some(()),
            Event::DocType(_) => return None,
            Event::Start(_) | Event::Empty(_) => {
                if depth == 0 {
                    if root {
                        return None;
                    }
                    root = true;
                }
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                }
            }
            Event::End(_) => depth = depth.checked_sub(1)?,
            _ => {}
        }
        if !visit(event) {
            return Some(());
        }
        buf.clear();
    }
}

#[derive(Default)]
pub struct Rows {
    pub tracks: Vec<PlayedTrack>,
    pub skipped: usize,
    pub drives: BTreeSet<char>,
}

/// 解析後、補正や VirtualDJ の曲情報の補完をする前の項目に絞る。
/// PlayedTrack に項目が増えても自動的にキャッシュへ保存しない。
#[derive(Serialize, Deserialize)]
struct CachedTrack {
    id: String,
    history: Option<String>,
    content: Option<String>,
    recorded: i64,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    genre: Option<String>,
    comment: Option<String>,
    key: Option<String>,
    bpm: Option<f64>,
    length: Option<f64>,
}

#[derive(Serialize, Deserialize)]
struct CachedRows {
    tracks: Vec<CachedTrack>,
    skipped: usize,
    drives: BTreeSet<char>,
}

impl CachedRows {
    fn encode(key: Key, rows: &Rows) -> Option<Entry> {
        let tracks = rows
            .tracks
            .iter()
            .map(|t| CachedTrack {
                id: t.song_history_id.clone(),
                history: t.history_id.clone(),
                content: t.content_id.clone(),
                recorded: t.created_at_utc.timestamp_micros(),
                title: t.title.clone(),
                artist: t.artist.clone(),
                album: t.album.clone(),
                genre: t.genre.clone(),
                comment: t.comment.clone(),
                key: t.key.clone(),
                bpm: t.bpm,
                length: t.length_seconds,
            })
            .collect();
        Entry::encode(
            key,
            &Self {
                tracks,
                skipped: rows.skipped,
                drives: rows.drives.clone(),
            },
        )
    }

    fn decode(self) -> Option<Rows> {
        let mut tracks = Vec::with_capacity(self.tracks.len());
        for cached in self.tracks {
            let mut track = PlayedTrack::minimal(
                &cached.id,
                DateTime::from_timestamp_micros(cached.recorded)?,
            );
            track.history_id = cached.history;
            track.content_id = cached.content;
            track.title = cached.title;
            track.artist = cached.artist;
            track.album = cached.album;
            track.genre = cached.genre;
            track.comment = cached.comment;
            track.key = cached.key;
            track.bpm = cached.bpm;
            track.length_seconds = cached.length;
            tracks.push(track);
        }
        Some(Rows {
            tracks,
            skipped: self.skipped,
            drives: self.drives,
        })
    }
}

pub(crate) struct HistoryCache<'a> {
    pub db: &'a CacheDb,
    pub kind: Kind,
    pub zone: &'a str,
}

#[derive(Default)]
pub struct Files {
    parsed: BTreeMap<PathBuf, (Stamp, Rows)>,
    // 一覧・選んだ回・Rewind の間で、変更のない全期間を何度も複製しない。
    snapshot: Option<Arc<Rows>>,
}

pub fn paths(home: &Path, matches: fn(&str) -> bool) -> io::Result<impl Iterator<Item = PathBuf>> {
    Ok(home.join("History").read_dir()?.filter_map(move |e| {
        let entry = e.ok()?;
        if !matches(entry.file_name().to_str()?) || !entry.file_type().ok()?.is_file() {
            return None;
        }
        Some(entry.path())
    }))
}

impl Files {
    /// ファイルが変わっていなくても、次の refresh で一覧を作り直し、finish をもう一度呼ぶ。
    pub fn finish_again(&mut self) {
        self.snapshot = None;
    }

    /// 変更のあったファイルだけを読み直す。削除済みの分は次の一覧に残さない。
    pub fn refresh(
        &mut self,
        home: &Path,
        matches: fn(&str) -> bool,
        parse: impl Fn(&str, Input) -> Option<Rows>,
        force: bool,
        cache: HistoryCache<'_>,
        finish: impl FnOnce(&mut Rows),
    ) -> Result<Arc<Rows>, &'static str> {
        let mut changed = force;
        let mut current = HashSet::new();
        let mut updates = Vec::new();
        let mut failed = 0;
        for path in paths(home, matches).map_err(|_| "history_missing")? {
            let Some(before) = stamp(&path) else {
                failed += 1;
                continue;
            };
            if !force && self.parsed.get(&path).is_some_and(|v| v.0 == before) {
                current.insert(path);
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|n| n.to_str())
                .ok_or("history_unreadable")?;
            // 元のファイルが今も読み取れるときだけ保存済みの結果を使う。
            let Ok(file) = input(&path) else {
                failed += 1;
                continue;
            };
            let key = Key::new(&path, before, cache.zone.as_bytes());
            let cached = if force {
                None
            } else {
                cache
                    .db
                    .load::<CachedRows>(cache.kind, key)
                    .and_then(CachedRows::decode)
            };
            let hit = cached.is_some();
            let parsed = cached.or_else(|| parse(name, file));
            if let Some(data) = parsed.filter(|_| stamp(&path) == Some(before)) {
                if !hit {
                    updates.extend(CachedRows::encode(key, &data));
                }
                self.parsed.insert(path.clone(), (before, data));
                current.insert(path);
                changed = true;
            } else {
                failed += 1;
                // 前に読んだ値を、今も残っている演奏として書き出さない。
            }
        }
        changed |= current.len() != self.parsed.len();
        if changed || self.snapshot.is_none() || failed > 0 {
            let keep = current.iter().map(|path| file_id(path)).collect();
            cache.db.refresh(cache.kind, &updates, Some(&keep));
        }
        if current.is_empty() {
            self.snapshot = None;
            self.parsed.clear();
            return Err(if failed > 0 {
                "history_unreadable"
            } else {
                "history_missing"
            });
        }
        self.parsed.retain(|k, _| current.contains(k));
        if !changed && failed == 0 {
            if let Some(rows) = &self.snapshot {
                return Ok(rows.clone());
            }
        }
        let mut all = Rows {
            skipped: failed,
            ..Rows::default()
        };
        for (_, rows) in self.parsed.values() {
            all.skipped += rows.skipped;
            all.drives.extend(&rows.drives);
            all.tracks.extend_from_slice(&rows.tracks);
        }
        all.tracks.sort_by_key(|t| t.created_at_utc);
        for (i, t) in all.tracks.iter_mut().enumerate() {
            t.rowid = i as i64;
        }
        finish(&mut all);
        let rows = Arc::new(all);
        self.snapshot = (failed == 0).then(|| rows.clone());
        Ok(rows)
    }
}

#[derive(Default)]
pub struct Delay {
    cached: Option<(PathBuf, Stamp, Option<i64>)>,
}

impl Delay {
    pub fn read(
        &mut self,
        path: &Path,
        parse: fn(Input) -> Option<i64>,
        force: bool,
        db: &CacheDb,
        kind: Kind,
    ) -> Option<i64> {
        let before = stamp(path)?;
        if !force {
            if let Some((p, s, v)) = &self.cached {
                if p == path && *s == before {
                    return *v;
                }
            }
        }
        let key = Key::new(path, before, &[]);
        let file = input(path).ok()?;
        let valid = |v: &i64| (0..=crate::settings::PLAYED_TIME_MAX).contains(v);
        let stored = if force {
            None
        } else {
            db.load(kind, key).filter(valid)
        };
        let value = stored.or_else(|| parse(file).filter(valid));
        if stamp(path) != Some(before) {
            return None;
        }
        if stored.is_none() {
            db.store(kind, key, &value);
        }
        self.cached = Some((path.to_owned(), before, value));
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_cache_reuses_only_unchanged_readable_files_and_respects_forced_refresh() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("demo");
        let folder = home.join("History");
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&folder).unwrap();
        let a = folder.join("first.m3u");
        let b = folder.join("second.m3u");
        std::fs::write(&a, "first").unwrap();
        std::fs::write(&b, "second").unwrap();
        let calls = std::cell::Cell::new(0);
        let run = |zone: &str, force| {
            let disk = CacheDb::for_app(&data, &[Some(&home)]);
            let mut files = Files::default();
            files
                .refresh(
                    &home,
                    |s| s.ends_with(".m3u"),
                    |id, _file| {
                        calls.set(calls.get() + 1);
                        let mut t =
                            PlayedTrack::minimal(id, DateTime::from_timestamp(100, 0).unwrap());
                        t.content_id = Some("demo:opaque".into());
                        let mut rows = Rows::default();
                        rows.tracks.push(t);
                        Some(rows)
                    },
                    force,
                    HistoryCache {
                        db: &disk,
                        kind: Kind::VirtualDj,
                        zone,
                    },
                    |_| {},
                )
                .unwrap()
        };
        let rows = run("UTC", false);
        assert_eq!(calls.get(), 2);
        assert_eq!(run("UTC", false).tracks, rows.tracks);
        assert_eq!(calls.get(), 2);
        std::fs::write(&a, "changed").unwrap();
        assert_eq!(run("UTC", false).tracks.len(), 2);
        assert_eq!(calls.get(), 3);
        std::fs::remove_file(&b).unwrap();
        assert_eq!(run("UTC", false).tracks.len(), 1);
        assert_eq!(calls.get(), 3);
        run("Asia/Tokyo", false);
        assert_eq!(calls.get(), 4);
        run("Asia/Tokyo", true);
        assert_eq!(calls.get(), 5);
    }

    #[test]
    fn file_cache_preserves_lengths_and_calculated_bpm_exactly() {
        let key = Key::new(Path::new("test.m3u"), (SystemTime::UNIX_EPOCH, 0), &[]);
        let mut rows = Rows::default();
        for i in 0..100 {
            let mut track = PlayedTrack::minimal("song", DateTime::from_timestamp(i, 0).unwrap());
            track.bpm = Some(60.0 / (0.45 + i as f64 / 10000.0));
            track.length_seconds = Some(234.832 + i as f64 / 1000.0);
            rows.tracks.push(track);
        }
        let tmp = tempfile::tempdir().unwrap();
        let db = CacheDb::for_app(tmp.path(), &[]);
        let entry = CachedRows::encode(key, &rows).unwrap();
        db.refresh(Kind::VirtualDj, &[entry], None);
        let cached = db
            .load::<CachedRows>(Kind::VirtualDj, key)
            .unwrap()
            .decode()
            .unwrap();
        assert_eq!(rows.tracks.len(), cached.tracks.len());
        for (old, loaded) in rows.tracks.iter().zip(&cached.tracks) {
            assert_eq!(old.bpm, loaded.bpm);
            assert_eq!(old.length_seconds, loaded.length_seconds);
        }
    }

    #[test]
    fn allows_concurrent_writes_and_rename() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("History.m3u");
        std::fs::write(&path, "demo").unwrap();
        let reader = super::input(&path).unwrap();
        std::fs::write(&path, "new").unwrap();
        std::fs::rename(path, dir.path().join("other.m3u")).unwrap();
        drop(reader);
    }
}
