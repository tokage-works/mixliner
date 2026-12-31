//! Traktor Pro 4。終了時に書かれる履歴の中だけで曲情報と再生記録を照合する。
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use quick_xml::events::{BytesStart, Event};

use crate::cache_db::{CacheDb, Kind};
use crate::file_history::{
    attribute, exact_attribute, number, paths, track_id, xml, Delay, Files, HistoryCache, Input,
    Rows,
};
use crate::model::{PlayedTime, PlayedTimeSource, PlayedTrack};
use crate::sync::lock;
use crate::timing::local_to_utc;

/// 保存や画面から受け付けるのは版番号だけ。ディレクトリを指定させない。
pub fn version(name: &str) -> Option<(u32, u32)> {
    let mut parts = name.strip_prefix("4.")?.split('.');
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    (name == format!("4.{minor}.{patch}")).then_some((minor, patch))
}

fn history_name(name: &str) -> bool {
    let Some(stamp) = name
        .strip_prefix("history_")
        .and_then(|s| s.strip_suffix(".nml"))
    else {
        return false;
    };
    stamp.len() == 21 && chrono::NaiveDateTime::parse_from_str(stamp, "%Yy%mm%dd_%Hh%Mm%Ss").is_ok()
}

fn delay(file: Input) -> Option<i64> {
    let mut value = None;
    xml(file, |event| {
        if let Event::Start(tag) | Event::Empty(tag) = event {
            if tag.name().as_ref() == "Entry"
                && tag
                    .try_get_attribute("Name")
                    .ok()
                    .flatten()
                    .is_some_and(|a| a.value == "Transport.PlayedStateDelay")
            {
                value = attribute(&tag, "Value")
                    .and_then(|s| s.parse::<f64>().ok())
                    .filter(|v| {
                        v.is_finite() && *v >= 0. && *v <= crate::settings::PLAYED_TIME_MAX as f64
                    })
                    .map(|v| v.round() as i64);
                return false;
            }
        }
        true
    })?;
    value
}

fn recorded(tag: &BytesStart<'_>, zone: &str) -> Option<DateTime<Utc>> {
    let date = attribute(tag, "STARTDATE")?.parse::<u32>().ok()?;
    let seconds = attribute(tag, "STARTTIME")?.parse::<u32>().ok()?;
    let year = (date >> 16) as i32;
    if !(1..=9999).contains(&year) {
        return None;
    }
    let day = NaiveDate::from_ymd_opt(year, (date >> 8) & 255, date & 255)?;
    let time = NaiveTime::from_num_seconds_from_midnight_opt(seconds, 0)?;
    local_to_utc(day.and_time(time), zone)
}

#[derive(Default)]
struct Entry {
    id: Option<String>,
    recorded: Option<DateTime<Utc>>,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    genre: Option<String>,
    comment: Option<String>,
    key: Option<String>,
    length: Option<f64>,
    bpm: Option<f64>,
}

impl Entry {
    fn read(&mut self, tag: &BytesStart<'_>, collection: bool, zone: &str) {
        match (collection, tag.name().as_ref()) {
            (true, "ENTRY") => {
                self.title = attribute(tag, "TITLE");
                self.artist = attribute(tag, "ARTIST");
            }
            (true, "LOCATION") => {
                if let (Some(volume), Some(dir), Some(file)) = (
                    exact_attribute(tag, "VOLUME"),
                    exact_attribute(tag, "DIR"),
                    exact_attribute(tag, "FILE"),
                ) {
                    self.id = Some(track_id("traktor", &format!("{volume}{dir}{file}")));
                }
            }
            (true, "ALBUM") => self.album = attribute(tag, "TITLE"),
            (true, "INFO") => {
                self.genre = attribute(tag, "GENRE");
                self.comment = attribute(tag, "COMMENT");
                self.key = attribute(tag, "KEY");
                self.length = attribute(tag, "PLAYTIME_FLOAT").as_deref().and_then(number);
            }
            (true, "TEMPO") => self.bpm = attribute(tag, "BPM").as_deref().and_then(number),
            (false, "PRIMARYKEY") if attribute(tag, "TYPE").as_deref() == Some("TRACK") => {
                self.id = exact_attribute(tag, "KEY").map(|p| track_id("traktor", &p));
            }
            // PLAYEDPUBLIC=0 にも実際の演奏がある。DURATION は曲長ではない。
            (false, "EXTENDEDDATA")
                if attribute(tag, "EXTENDEDTYPE").as_deref() == Some("HistoryData") =>
            {
                self.recorded = recorded(tag, zone);
            }
            _ => {}
        }
    }
}

fn nml(name: &str, file: Input, zone: &str, version: &str) -> Option<Rows> {
    let mut songs = HashMap::new();
    let mut plays = Vec::new();
    let mut entry = None;
    let mut collection = false;
    let mut protocol = false;
    let mut nml = false;
    xml(file, |event| {
        match event {
            Event::Start(ref tag) | Event::Empty(ref tag) => {
                match tag.name().as_ref() {
                    "NML" => nml = true,
                    "COLLECTION" => collection = true,
                    "PLAYLIST" => protocol = attribute(tag, "TYPE").as_deref() == Some("PROTOCOL"),
                    "ENTRY" if collection || protocol => entry = Some(Entry::default()),
                    _ => {}
                }
                if let Some(current) = entry.as_mut() {
                    current.read(tag, collection, zone);
                }
            }
            Event::End(tag) => match tag.name().as_ref() {
                "COLLECTION" => collection = false,
                "PLAYLIST" => protocol = false,
                "ENTRY" => {
                    if let Some(current) = entry.take() {
                        if collection {
                            if let Some(id) = &current.id {
                                songs.insert(id.clone(), current);
                            }
                        } else if protocol {
                            plays.push((current.id, current.recorded));
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
        true
    })?;
    if !nml {
        return None;
    }
    let history = format!("traktor:{version}:{name}");
    let mut rows = Rows::default();
    for (index, (id, time)) in plays.into_iter().enumerate() {
        let Some(time) = time else {
            rows.skipped += 1;
            continue;
        };
        let mut t = PlayedTrack::minimal(&format!("{history}:{index}"), time);
        t.history_id = Some(history.clone());
        t.content_id = id;
        if let Some(song) = t.content_id.as_ref().and_then(|k| songs.get(k)) {
            t.title = song.title.clone();
            t.artist = song.artist.clone();
            t.album = song.album.clone();
            t.genre = song.genre.clone();
            t.comment = song.comment.clone();
            t.key = song.key.clone();
            t.bpm = song.bpm;
            t.length_seconds = song.length;
        }
        rows.tracks.push(t);
    }
    Some(rows)
}

pub struct Traktor {
    root: PathBuf,
    zone: String,
    disk: Arc<CacheDb>,
    files: Mutex<Files>,
    delay: Mutex<Delay>,
}

impl Traktor {
    pub fn new(root: PathBuf, zone: String, disk: Arc<CacheDb>) -> Self {
        Self {
            root,
            zone,
            disk,
            files: Mutex::default(),
            delay: Mutex::default(),
        }
    }

    pub fn versions(&self) -> Vec<String> {
        let Ok(entries) = self.root.read_dir() else {
            return Vec::new();
        };
        let mut candidates: Vec<_> = entries
            .filter_map(|item| {
                let entry = item.ok()?;
                let name = entry.file_name().into_string().ok()?;
                let v = name.strip_prefix("Traktor ")?;
                let key = version(v)?;
                paths(&entry.path(), history_name).ok()?.next()?;
                Some((key, v.to_owned()))
            })
            .collect();
        candidates.sort_unstable_by_key(|(key, _)| std::cmp::Reverse(*key));
        candidates.into_iter().map(|(_, v)| v).collect()
    }

    pub fn selected(&self, preferred: Option<&str>) -> Option<String> {
        let versions = self.versions();
        versions
            .iter()
            .find(|v| Some(v.as_str()) == preferred)
            .or_else(|| versions.first())
            .cloned()
    }

    fn home(&self, v: &str) -> Option<PathBuf> {
        version(v)?;
        Some(self.root.join(format!("Traktor {v}")))
    }

    pub fn seconds(&self, v: &str, force: bool) -> Option<i64> {
        let file = self.home(v)?.join("Traktor Settings.tsi");
        lock(&self.delay).read(&file, delay, force, &self.disk, Kind::PlayedStateDelay)
    }

    pub fn played(&self, v: &str, manual: Option<i64>) -> PlayedTime {
        let (seconds, source) = if let Some(s) = manual {
            (s, PlayedTimeSource::TraktorManual)
        } else if let Some(s) = self.seconds(v, false) {
            (s, PlayedTimeSource::Traktor)
        } else {
            (10, PlayedTimeSource::TraktorDefault)
        };
        PlayedTime { seconds, source }
    }

    pub fn read(&self, v: &str, force: bool) -> Result<Arc<Rows>, &'static str> {
        let home = self.home(v).ok_or("history_missing")?;
        lock(&self.files).refresh(
            &home,
            history_name,
            |name, file| nml(name, file, &self.zone, v),
            force,
            HistoryCache {
                db: &self.disk,
                kind: Kind::Traktor,
                zone: &self.zone,
            },
            |_| {},
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_history::input;
    use std::fs;

    #[test]
    fn only_history_entries_with_valid_timestamps() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("sample.nml");
        let row = |date: u32, time: u32| {
            format!(
                r#"<ENTRY><EXTENDEDDATA STARTDATE="{date}" STARTTIME="{time}" EXTENDEDTYPE="HistoryData"/></ENTRY>"#
            )
        };
        let date = 2024 * 65536 + 2 * 256 + 29;
        let valid = row(date, 86399);
        fs::write(&file,format!(r#"<NML><PLAYLISTS><PLAYLIST TYPE="LIST">{valid}</PLAYLIST><PLAYLIST TYPE="PROTOCOL">{valid}{}{}</PLAYLIST></PLAYLISTS></NML>"#,row(date,86400),row(date+1,0))).unwrap();
        let rows = nml("sample", input(&file).unwrap(), "Asia/Tokyo", "4.6.0").unwrap();
        assert_eq!(rows.skipped, 2);
        assert_eq!(rows.tracks.len(), 1);
        assert_eq!(
            rows.tracks[0].created_at_utc.to_rfc3339(),
            "2024-02-29T14:59:59+00:00"
        );
        fs::write(&file, "<NML><ENTRY>").unwrap();
        assert!(nml("sample", input(&file).unwrap(), "UTC", "4.6.0").is_none());
    }

    #[test]
    fn song_information_is_found_for_file_names_with_outer_spaces() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("sample.nml");
        let date = 2026 * 65536 + 11 * 256 + 1;
        let mut songs = String::new();
        let mut plays = String::new();
        for (i, (folder, name)) in [
            ("/:Music/:", " Leading.mp3"),
            ("/:Music/:", "Leading.mp3"),
            ("/:Music/: Folder /:", "Trailing.stem "),
        ]
        .iter()
        .enumerate()
        {
            songs.push_str(&format!(
                r#"<ENTRY TITLE=" Song {i} "><LOCATION DIR="{folder}" FILE="{name}" VOLUME="C:"/></ENTRY>"#
            ));
            plays.push_str(&format!(
                r#"<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="C:{folder}{name}"/><EXTENDEDDATA STARTDATE="{date}" STARTTIME="{i}" EXTENDEDTYPE="HistoryData"/></ENTRY>"#
            ));
        }
        fs::write(&path, format!(r#"<NML><COLLECTION>{songs}</COLLECTION><PLAYLISTS><PLAYLIST TYPE="PROTOCOL">{plays}</PLAYLIST></PLAYLISTS></NML>"#)).unwrap();
        let rows = nml("sample", input(&path).unwrap(), "UTC", "4.6.0").unwrap();
        let titles: Vec<_> = rows.tracks.iter().map(|t| t.title.as_deref()).collect();
        // 空白だけが違うファイルは別の曲。曲名の前後の空白は、これまでどおり除く
        assert_eq!(titles, [Some("Song 0"), Some("Song 1"), Some("Song 2")]);
    }

    #[test]
    fn only_extract_delay_and_round_to_integer_seconds() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = tmp.path().join("Traktor Settings.tsi");
        for (value, want) in [
            ("0.000000", Some(0)),
            ("12.6", Some(13)),
            ("-1", None),
            ("10000", None),
            ("inf", None),
        ] {
            fs::write(&settings,format!(r#"<Root><Entry Name="Other" Value="888"/><Entry Name="Transport.PlayedStateDelay" Value="{value}"/></Root>"#)).unwrap();
            assert_eq!(delay(input(&settings).unwrap()), want);
        }
    }
}
