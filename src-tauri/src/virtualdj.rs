//! VirtualDJ 8 の日別履歴。#EXTVDJ: は XML ではなく、& もそのまま入る。
use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::cache_db::{CacheDb, Key, Kind};
use crate::file_history::{
    attribute, input, number, paths, stamp, track_id, xml, Delay, Files, HistoryCache, Input, Rows,
    Stamp,
};
use crate::model::{PlayedTime, PlayedTimeSource, PlayedTrack};
use crate::rewind::BREAK_SECONDS;
use crate::sync::lock;

fn history_name(name: &str) -> bool {
    name.len() == 14
        && name
            .strip_suffix(".m3u")
            .is_some_and(|date| crate::model::clean_date(date).is_some())
}

fn delay(file: Input) -> Option<i64> {
    let mut inside = false;
    let mut value = None;
    xml(file, |event| {
        match event {
            Event::Start(tag) => inside = tag.name().as_ref() == "historyDelay",
            Event::Text(text) if inside => {
                value = text.trim().parse().ok();
            }
            Event::End(tag) if tag.name().as_ref() == "historyDelay" => return false,
            _ => {}
        }
        true
    })?;
    value
}

fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let text = line
        .split_once(&format!("<{name}>"))?
        .1
        .split_once(&format!("</{name}>"))?
        .0
        .trim();
    (!text.is_empty()).then_some(text)
}

fn m3u(name: &str, file: Input) -> Option<Rows> {
    let mut rows = Rows::default();
    let mut pending = None;
    for (i, line) in file.lines().enumerate() {
        let line = line.ok()?;
        let text = line.trim_start_matches('\u{feff}').trim();
        if let Some(meta) = text.strip_prefix("#EXTVDJ:") {
            if pending.replace((i, meta.to_string())).is_some() {
                rows.skipped += 1;
            }
            continue;
        }
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        let Some((index, meta)) = pending.take() else {
            continue;
        };
        let Some(utc) = field(&meta, "lastplaytime")
            .and_then(|s| s.parse().ok())
            .and_then(|v| DateTime::<Utc>::from_timestamp(v, 0))
            .filter(|v| v.timestamp() > 0 && v.timestamp() < 253402300800)
        else {
            rows.skipped += 1;
            continue;
        };
        let mut track = PlayedTrack::minimal(&format!("virtualdj:{name}:{index}"), utc);
        track.title = field(&meta, "title").map(str::to_owned);
        track.artist = field(&meta, "artist").map(str::to_owned);
        track.length_seconds = field(&meta, "songlength").and_then(number);
        let path = text.replace('/', "\\");
        if let [drive, b':', b'\\', ..] = path.as_bytes() {
            if drive.is_ascii_alphabetic() {
                rows.drives.insert(drive.to_ascii_uppercase() as char);
            }
        }
        track.content_id = Some(track_id("virtualdj", &path));
        rows.tracks.push(track);
    }
    // 追記中の末尾（場所の行がまだない）は次の読み直しで扱う。
    Some(rows)
}

#[derive(Default, Serialize, Deserialize)]
struct Tags {
    artist: Option<String>,
    title: Option<String>,
    album: Option<String>,
    genre: Option<String>,
    label: Option<String>,
    key: Option<String>,
    scan_key: Option<String>,
    bpm: Option<f64>,
}

fn database(file: Input, wanted: &HashSet<&str>) -> Option<HashMap<String, Tags>> {
    let mut result = HashMap::new();
    let mut current = None;
    xml(file, |event| {
        match event {
            Event::Start(ref tag) | Event::Empty(ref tag) => match tag.name().as_ref() {
                "Song" => {
                    current = attribute(tag, "FilePath")
                        .map(|p| track_id("virtualdj", &p.replace('/', "\\")))
                        .filter(|id| wanted.contains(id.as_str()));
                }
                "Tags" => {
                    if let Some(t) = current
                        .as_ref()
                        .map(|id| result.entry(id.clone()).or_insert_with(Tags::default))
                    {
                        t.artist = attribute(tag, "Author");
                        t.title = attribute(tag, "Title");
                        t.album = attribute(tag, "Album");
                        t.genre = attribute(tag, "Genre");
                        t.label = attribute(tag, "Label");
                        t.key = attribute(tag, "Key");
                    }
                }
                "Scan" => {
                    if let Some(t) = current
                        .as_ref()
                        .map(|id| result.entry(id.clone()).or_insert_with(Tags::default))
                    {
                        t.scan_key = attribute(tag, "Key");
                        t.bpm = attribute(tag, "Bpm")
                            .as_deref()
                            .and_then(number)
                            .map(|seconds| 60. / seconds)
                            .filter(|v| v.is_finite());
                    }
                }
                _ => {}
            },
            Event::End(tag) if tag.name().as_ref() == "Song" => current = None,
            _ => {}
        }
        true
    })?;
    Some(result)
}

#[derive(Default)]
struct Cache {
    files: Files,
    lookup: Lookup,
}

#[derive(Default)]
struct Lookup {
    tags: HashMap<String, Tags>,
    searched: HashSet<String>,
    /// 読めなかった曲情報のファイルと、そのときの状態。同じ中身を何度も解析しないために覚える
    failed: Vec<(PathBuf, Failure)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Failure {
    /// 開けない、または読んでいる間に変わった。次に必ず読み直す
    Busy,
    /// 最後まで解析できなかった。ファイルが変わるまで読み直さない
    Broken(Stamp),
}

impl Lookup {
    fn should_retry(&self) -> bool {
        self.failed.iter().any(|(path, failure)| match failure {
            Failure::Busy => true,
            Failure::Broken(seen) => stamp(path) != Some(*seen),
        })
    }
}

pub struct VirtualDj {
    home: PathBuf,
    drives: bool,
    disk: Arc<CacheDb>,
    cache: Mutex<Cache>,
    delay: Mutex<Delay>,
}

impl VirtualDj {
    pub fn new((home, drives): (PathBuf, bool), disk: Arc<CacheDb>) -> Self {
        Self {
            home,
            drives,
            disk,
            cache: Mutex::default(),
            delay: Mutex::default(),
        }
    }
    pub fn available(&self) -> bool {
        paths(&self.home, history_name).is_ok_and(|mut p| p.next().is_some())
    }
    pub fn seconds(&self, force: bool) -> Option<i64> {
        lock(&self.delay).read(
            &self.home.join("settings.xml"),
            delay,
            force,
            &self.disk,
            Kind::HistoryDelay,
        )
    }
    pub fn played(&self, manual: Option<i64>) -> PlayedTime {
        let (seconds, source) = if let Some(v) = manual {
            (v, PlayedTimeSource::VirtualDjManual)
        } else if let Some(v) = self.seconds(false) {
            (v, PlayedTimeSource::VirtualDj)
        } else {
            (45, PlayedTimeSource::VirtualDjDefault)
        };
        PlayedTime { seconds, source }
    }

    pub fn read(&self, force: bool) -> Result<Arc<Rows>, &'static str> {
        let mut cache = lock(&self.cache);
        let Cache { files, lookup } = &mut *cache;
        // 曲情報を読み損ねたままなら、履歴が変わっていなくても補い直す。
        if lookup.should_retry() {
            files.finish_again();
        }
        files.refresh(
            &self.home,
            history_name,
            m3u,
            force,
            HistoryCache {
                db: &self.disk,
                kind: Kind::VirtualDj,
                zone: "",
            },
            |rows| self.complete(rows, lookup, force),
        )
    }

    fn read_tags(
        &self,
        path: &Path,
        wanted: &HashSet<&str>,
        requested: &[u8],
        force: bool,
    ) -> Result<HashMap<String, Tags>, Failure> {
        let before = stamp(path).ok_or(Failure::Busy)?;
        let file = input(path).map_err(|_| Failure::Busy)?;
        let key = Key::new(path, before, requested);
        if !force {
            if let Some(tags) = self.disk.load(Kind::Tags, key) {
                return if stamp(path) == Some(before) {
                    Ok(tags)
                } else {
                    Err(Failure::Busy)
                };
            }
        }
        let found = database(file, wanted);
        // 読み取りの途中で差し替わった場合は、補完結果を採用しない。
        if stamp(path) != Some(before) {
            return Err(Failure::Busy);
        }
        let found = found.ok_or(Failure::Broken(before))?;
        self.disk.store(Kind::Tags, key, &found);
        Ok(found)
    }

    fn complete(&self, rows: &mut Rows, cache: &mut Lookup, force: bool) {
        let mut session = None;
        let mut prev = None;
        for t in &mut rows.tracks {
            if prev.is_none_or(|p: DateTime<Utc>| {
                (t.created_at_utc - p).num_seconds() >= BREAK_SECONDS
            }) {
                session = Some(t.song_history_id.clone());
            }
            t.history_id = session.clone();
            prev = Some(t.created_at_utc);
        }
        // 演奏中は database.xml だけが毎秒変わることがある。未知の曲か明示的な更新時に限る。
        {
            let wanted: HashSet<_> = rows
                .tracks
                .iter()
                .filter_map(|t| t.content_id.as_deref())
                .collect();
            if !wanted.is_empty()
                && (force || wanted.iter().any(|id| !cache.searched.contains(*id)))
            {
                let mut files = Vec::new();
                if self.drives {
                    for drive in rows
                        .drives
                        .iter()
                        .filter(|d| crate::shell::local_drive(**d))
                    {
                        files.push(PathBuf::from(format!(r"{drive}:\VirtualDJ\database.xml")));
                    }
                }
                let home = self.home.join("database.xml");
                if !files.contains(&home) {
                    files.push(home);
                }
                // 曲の場所そのものを残さず、今回必要な ID の組が同じ場合だけ読み直しを省く。
                let mut ids = wanted.iter().copied().collect::<Vec<_>>();
                ids.sort_unstable();
                let mut hasher = Sha256::new();
                for id in ids {
                    hasher.update(id.as_bytes());
                }
                let requested = hasher.finalize();
                let mut tags = HashMap::new();
                let mut failed = Vec::new();
                for file in files {
                    if tags.len() == wanted.len() {
                        break;
                    }
                    if !file.is_file() {
                        continue;
                    }
                    match self.read_tags(&file, &wanted, &requested, force) {
                        Ok(found) => {
                            for (id, t) in found {
                                tags.entry(id).or_insert(t);
                            }
                        }
                        Err(failure) => failed.push((file, failure)),
                    }
                }
                if failed.is_empty() {
                    cache.tags = tags;
                    cache.searched = wanted.into_iter().map(str::to_owned).collect();
                } else {
                    cache.tags.extend(tags);
                    cache.searched.clear();
                }
                cache.failed = failed;
            }
        }
        for t in &mut rows.tracks {
            if let Some(tags) = t.content_id.as_ref().and_then(|id| cache.tags.get(id)) {
                if t.title.is_none() {
                    t.title = tags.title.clone();
                }
                if t.artist.is_none() {
                    t.artist = tags.artist.clone();
                }
                t.album = tags.album.clone();
                t.label = tags.label.clone();
                t.genre = tags.genre.clone();
                t.key = tags.scan_key.as_ref().or(tags.key.as_ref()).cloned();
                t.bpm = tags.bpm;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn only_refresh_metadata_for_new_music_or_explicit_reload() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::create_dir(dir.join("History")).unwrap();
        let file = dir.join("History/2026-01-01.m3u");
        let db = dir.join("database.xml");
        let one = "#EXTVDJ:<lastplaytime>1767225645</lastplaytime>\nF:\\A.flac\n";
        fs::write(&file, one).unwrap();
        let xml = |artist: &str| {
            format!(
                r#"<VirtualDJ_Database><Song FilePath="F:\A.flac"><Tags Author="{artist}" Title="Sample" Key="C"/><Scan Bpm="0"/></Song><Song FilePath="G:\B.flac"><Tags Title="Second"/></Song></VirtualDJ_Database>"#
            )
        };
        fs::write(&db, xml("Artist")).unwrap();
        let app = VirtualDj::new((dir.to_owned(), false), Arc::new(CacheDb::default()));
        let first = app.read(false).unwrap();
        assert_eq!(first.tracks[0].artist.as_deref(), Some("Artist"));
        assert_eq!(first.tracks[0].key.as_deref(), Some("C"));
        assert_eq!(first.tracks[0].bpm, None);
        fs::write(&db, xml("Updated")).unwrap();
        assert!(Arc::ptr_eq(&first, &app.read(false).unwrap()));
        fs::write(&file, one.repeat(2)).unwrap();
        let repeated = app.read(false).unwrap();
        assert_eq!(repeated.tracks[0].artist.as_deref(), Some("Artist"));
        assert_eq!(
            first.tracks[0].song_history_id,
            repeated.tracks[0].song_history_id
        );
        assert_ne!(
            repeated.tracks[0].song_history_id,
            repeated.tracks[1].song_history_id
        );
        fs::write(
            &file,
            format!("{one}{one}{}", one.replace("F:\\A", "G:\\B")),
        )
        .unwrap();
        let updated = app.read(false).unwrap();
        assert_eq!(updated.tracks[0].artist.as_deref(), Some("Updated"));
        assert_eq!(updated.tracks[2].title.as_deref(), Some("Second"));
        assert_eq!(updated.drives.iter().collect::<String>(), "FG");
        fs::write(&db, "<broken>").unwrap();
        assert_eq!(app.read(true).unwrap().tracks.len(), 3);
        fs::remove_file(&db).unwrap();
        assert_eq!(app.read(true).unwrap().tracks[0].artist, None);
    }

    #[test]
    fn metadata_is_retried_after_a_failed_read_without_new_music() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::create_dir(dir.join("History")).unwrap();
        fs::write(
            dir.join("History/2026-01-01.m3u"),
            "#EXTVDJ:<lastplaytime>1767225645</lastplaytime>\nF:\\A.flac\n",
        )
        .unwrap();
        let db = dir.join("database.xml");
        let good = r#"<VirtualDJ_Database><Song FilePath="F:\A.flac"><Tags Author="Artist" Key="C"/><Scan Bpm="0.5"/></Song></VirtualDJ_Database>"#;
        // 書き込みの途中で終わっている
        fs::write(&db, &good[..good.len() - 30]).unwrap();
        let app = VirtualDj::new((dir.to_owned(), false), Arc::new(CacheDb::default()));
        let broken = app.read(false).unwrap();
        assert_eq!(broken.tracks.len(), 1);
        assert_eq!(broken.tracks[0].bpm, None);
        // 壊れたままなら解析し直さない
        assert!(Arc::ptr_eq(&broken, &app.read(false).unwrap()));

        fs::write(&db, good).unwrap();
        let fixed = app.read(false).unwrap();
        assert_eq!(fixed.tracks[0].bpm, Some(120.));
        assert_eq!(fixed.tracks[0].key.as_deref(), Some("C"));
        assert!(Arc::ptr_eq(&fixed, &app.read(false).unwrap()));

        // ほかのソフトが開いていて読めなかったときは、ファイルが変わらなくても読み直す
        let app = VirtualDj::new((dir.to_owned(), false), Arc::new(CacheDb::default()));
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _locked = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&db)
                .unwrap();
            assert_eq!(app.read(false).unwrap().tracks[0].bpm, None);
        }
        assert_eq!(app.read(false).unwrap().tracks[0].bpm, Some(120.));
    }
}
