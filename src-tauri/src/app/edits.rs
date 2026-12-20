//! セトリ編集・画像化のウィンドウでの編集（文字の上書きと、かけた時間のずらし）。
//!
//! 編集は開いているプレビューの中だけで持ち、DB にも設定にも書かない。
//! 元の曲は変えず、書き出すたびに編集を当てた複製を作る。

use std::collections::BTreeMap;

use chrono::{DateTime, TimeDelta, Utc};

use crate::export::common::py_format_g;
use crate::jscompat::py_strip;
use crate::model::PlayedTrack;

/// 編集できる項目（画面の列の順）
pub const EDIT_FIELDS: [&str; 8] = [
    "title", "artist", "album", "genre", "label", "comment", "bpm", "key",
];
/// 編集した文字の上限（文字数）
const TEXT_MAX: usize = 500;
/// BPM として受ける範囲
const BPM_MAX: f64 = 999.0;

#[derive(Debug, Clone, Default)]
pub(super) struct PreviewEdits {
    /// (曲の位置, 項目) -> 上書きした値。None は「空にした」
    text: BTreeMap<(usize, &'static str), Option<String>>,
    /// 曲の位置 -> その曲から後ろをずらす量（マイクロ秒）
    shifts: BTreeMap<usize, i64>,
}

fn field_id(name: &str) -> Option<&'static str> {
    EDIT_FIELDS.iter().copied().find(|field| *field == name)
}

/// 項目の今の値（画面の入力欄に出す文字）。曲名は DB の値で、読めない曲は空
pub(super) fn field_text(track: &PlayedTrack, field: &str) -> String {
    let text = |value: &Option<String>| value.clone().unwrap_or_default();
    match field {
        "title" => text(&track.title),
        "artist" => text(&track.artist),
        "album" => text(&track.album),
        "genre" => text(&track.genre),
        "label" => text(&track.label),
        "comment" => text(&track.comment),
        "bpm" => track.bpm.map_or_else(String::new, py_format_g),
        "key" => text(&track.key),
        _ => String::new(),
    }
}

fn set_field(track: &mut PlayedTrack, field: &str, value: Option<String>) {
    match field {
        "title" => track.title = value,
        "artist" => track.artist = value,
        "album" => track.album = value,
        "genre" => track.genre = value,
        "label" => track.label = value,
        "comment" => track.comment = value,
        "bpm" => track.bpm = value.and_then(|text| text.parse().ok()),
        "key" => track.key = value,
        _ => return,
    }
    // 上書きした項目は、もう「暗号化されていて読めない」項目ではない
    track.encrypted_fields.retain(|name| name != field);
}

impl PreviewEdits {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.shifts.is_empty()
    }

    /// 文字を上書きする。元の値と同じなら上書きを消す。
    pub fn set_text(
        &mut self,
        original: &[PlayedTrack],
        index: usize,
        field: &str,
        value: &str,
    ) -> Result<(), &'static str> {
        let field = field_id(field).ok_or("bad_request")?;
        let track = original.get(index).ok_or("bad_request")?;
        let cleaned: String = py_strip(value).chars().take(TEXT_MAX).collect();
        if field == "bpm" && !cleaned.is_empty() {
            let bpm: f64 = cleaned.parse().map_err(|_| "bad_value")?;
            if !bpm.is_finite() || bpm <= 0.0 || bpm > BPM_MAX {
                return Err("bad_value");
            }
        }
        if cleaned == field_text(track, field) {
            self.text.remove(&(index, field));
        } else {
            let value = (!cleaned.is_empty()).then_some(cleaned);
            self.text.insert((index, field), value);
        }
        Ok(())
    }

    pub fn edited_fields(&self, index: usize) -> Vec<&'static str> {
        EDIT_FIELDS
            .iter()
            .copied()
            .filter(|field| self.text.contains_key(&(index, *field)))
            .collect()
    }

    /// その曲の時刻のずれの合計（マイクロ秒）
    fn total_shift(&self, index: usize) -> i64 {
        self.shifts.range(..=index).map(|(_, micros)| micros).sum()
    }

    pub fn is_shifted(&self, index: usize) -> bool {
        self.total_shift(index) != 0
    }

    /// 編集を当てた曲と、各曲の次の曲の時刻。
    pub fn apply(
        &self,
        original: &[PlayedTrack],
        next_created_at: &[Option<DateTime<Utc>>],
    ) -> (Vec<PlayedTrack>, Vec<Option<DateTime<Utc>>>) {
        let mut tracks: Vec<PlayedTrack> = original.to_vec();
        for (index, track) in tracks.iter_mut().enumerate() {
            let shift = TimeDelta::microseconds(self.total_shift(index));
            track.created_at_utc += shift;
        }
        for ((index, field), value) in &self.text {
            if let Some(track) = tracks.get_mut(*index) {
                set_field(track, field, value.clone());
            }
        }
        let next = next_created_at
            .iter()
            .enumerate()
            .map(|(index, next)| {
                let next = (*next)?;
                // 次の曲が選んだ曲の次の曲なら、その曲の編集後の時刻。
                // 選んでいない曲なら、この曲と同じだけずらす
                match (original.get(index + 1), tracks.get(index + 1)) {
                    (Some(following), Some(edited)) if following.created_at_utc == next => {
                        Some(edited.created_at_utc)
                    }
                    _ => Some(next + TimeDelta::microseconds(self.total_shift(index))),
                }
            })
            .collect();
        (tracks, next)
    }

    /// 曲の経過（基準の曲からの秒数）を変える。後ろの曲もすべて同じだけずれる。
    /// 基準の曲とそれより前の曲は変えられない。前の曲より前にはできない。
    pub fn set_offset(
        &mut self,
        original: &[PlayedTrack],
        base_index: usize,
        index: usize,
        offset_seconds: i64,
    ) -> Result<(), &'static str> {
        if index <= base_index || index >= original.len() {
            return Err("bad_request");
        }
        let (edited, _) = self.apply(original, &[]);
        let base = edited[base_index].created_at_utc;
        let target = base + TimeDelta::seconds(offset_seconds);
        if target <= edited[index - 1].created_at_utc {
            return Err("bad_offset");
        }
        let delta = (target - edited[index].created_at_utc)
            .num_microseconds()
            .ok_or("bad_offset")?;
        let entry = self.shifts.entry(index).or_insert(0);
        *entry += delta;
        if *entry == 0 {
            self.shifts.remove(&index);
        }
        Ok(())
    }

    /// 曲の経過を seconds 秒ずらす（負なら早める）。後ろの曲もすべて同じだけずれる。
    /// 基準の曲とそれより前の曲は変えられない。前の曲より前にはできない。
    pub fn shift(
        &mut self,
        original: &[PlayedTrack],
        base_index: usize,
        index: usize,
        seconds: i64,
    ) -> Result<(), &'static str> {
        if index <= base_index || index >= original.len() {
            return Err("bad_request");
        }
        let (edited, _) = self.apply(original, &[]);
        let target = edited[index].created_at_utc + TimeDelta::seconds(seconds);
        if target <= edited[index - 1].created_at_utc {
            return Err("bad_offset");
        }
        let entry = self.shifts.entry(index).or_insert(0);
        *entry += seconds * 1_000_000;
        if *entry == 0 {
            self.shifts.remove(&index);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn track(id: &str, minute: u32) -> PlayedTrack {
        let mut t = PlayedTrack::minimal(
            id,
            Utc.with_ymd_and_hms(2026, 11, 26, 11, minute, 0).unwrap(),
        );
        t.title = Some(format!("T{id}"));
        t.artist = Some(format!("A{id}"));
        t
    }

    fn tracks() -> Vec<PlayedTrack> {
        vec![track("a", 0), track("b", 2), track("c", 4), track("d", 6)]
    }

    fn minutes(tracks: &[PlayedTrack]) -> Vec<i64> {
        let base = tracks[0].created_at_utc;
        tracks
            .iter()
            .map(|t| (t.created_at_utc - base).num_seconds())
            .collect()
    }

    #[test]
    fn text_edit_and_revert() {
        let original = tracks();
        let mut edits = PreviewEdits::default();
        edits
            .set_text(&original, 1, "title", "  新しい曲名 ")
            .unwrap();
        edits.set_text(&original, 1, "artist", "").unwrap();
        let (edited, _) = edits.apply(&original, &[]);
        assert_eq!(edited[1].title.as_deref(), Some("新しい曲名"));
        assert_eq!(edited[1].artist, None);
        assert_eq!(edits.edited_fields(1), vec!["title", "artist"]);
        // 元の値に戻すと上書きが消える
        edits.set_text(&original, 1, "title", "Tb").unwrap();
        assert_eq!(edits.edited_fields(1), vec!["artist"]);
        assert!(edits.set_text(&original, 1, "rowid", "x").is_err());
        assert!(edits.set_text(&original, 9, "title", "x").is_err());
    }

    #[test]
    fn bpm_must_be_a_number() {
        let original = tracks();
        let mut edits = PreviewEdits::default();
        assert_eq!(edits.set_text(&original, 0, "bpm", "abc"), Err("bad_value"));
        assert_eq!(edits.set_text(&original, 0, "bpm", "0"), Err("bad_value"));
        edits.set_text(&original, 0, "bpm", "128.5").unwrap();
        let (edited, _) = edits.apply(&original, &[]);
        assert_eq!(edited[0].bpm, Some(128.5));
    }

    #[test]
    fn title_edit_clears_encrypted_mark() {
        let mut original = tracks();
        original[2].title = None;
        original[2].encrypted_fields = vec!["title".to_string()];
        let mut edits = PreviewEdits::default();
        edits.set_text(&original, 2, "title", "読めた曲名").unwrap();
        let (edited, _) = edits.apply(&original, &[]);
        assert!(edited[2].encrypted_fields.is_empty());
    }

    #[test]
    fn shift_moves_the_track_and_following_ones() {
        let original = tracks();
        let mut edits = PreviewEdits::default();
        // 3 曲目（4:00）を 30 秒遅らせると、後ろの曲も 30 秒遅れる
        edits.shift(&original, 0, 2, 30).unwrap();
        let (edited, _) = edits.apply(&original, &[]);
        assert_eq!(minutes(&edited), vec![0, 120, 270, 390]);
        // 戻すと、ずれが消える
        edits.shift(&original, 0, 2, -30).unwrap();
        assert!(!edits.is_shifted(2));
        // 前の曲より前にはできない。基準の曲は変えられない
        assert_eq!(edits.shift(&original, 0, 2, -120), Err("bad_offset"));
        assert_eq!(edits.shift(&original, 0, 0, 10), Err("bad_request"));
    }

    #[test]
    fn offset_edit_shifts_following_tracks() {
        let original = tracks();
        let mut edits = PreviewEdits::default();
        // 3 曲目（4:00）を 3:30 にすると、後ろの曲も 30 秒早まる
        edits.set_offset(&original, 0, 2, 210).unwrap();
        let (edited, _) = edits.apply(&original, &[]);
        assert_eq!(minutes(&edited), vec![0, 120, 210, 330]);
        assert!(edits.is_shifted(3) && !edits.is_shifted(1));
        // 続けて 4 曲目を直すと、その分だけ足される
        edits.set_offset(&original, 0, 3, 400).unwrap();
        let (edited, _) = edits.apply(&original, &[]);
        assert_eq!(minutes(&edited), vec![0, 120, 210, 400]);
        // 前の曲より前にはできない。基準の曲は変えられない
        assert_eq!(edits.set_offset(&original, 0, 2, 120), Err("bad_offset"));
        assert_eq!(edits.set_offset(&original, 0, 0, 10), Err("bad_request"));
        assert_eq!(edits.set_offset(&original, 1, 1, 10), Err("bad_request"));
        // 元に戻すとずれが消える
        edits.set_offset(&original, 0, 2, 240).unwrap();
        edits.set_offset(&original, 0, 3, 360).unwrap();
        assert!(edits.is_empty());
    }

    #[test]
    fn next_created_at_follows_edits() {
        let original = tracks();
        let unselected = Utc.with_ymd_and_hms(2026, 11, 26, 11, 9, 0).unwrap();
        let next = vec![
            Some(original[1].created_at_utc),
            Some(original[2].created_at_utc),
            Some(original[3].created_at_utc),
            Some(unselected),
        ];
        let mut edits = PreviewEdits::default();
        edits.set_offset(&original, 0, 2, 180).unwrap();
        let (edited, next) = edits.apply(&original, &next);
        assert_eq!(next[1], Some(edited[2].created_at_utc));
        assert_eq!(next[2], Some(edited[3].created_at_utc));
        // 選んでいない次の曲は、最後の曲と同じだけずらす（60 秒早まる）
        assert_eq!(next[3], Some(unselected - TimeDelta::seconds(60)));
    }
}
