//! Rewind（1 年のまとめ）のウィンドウから呼ばれる処理（集計、背景の選択、テキストと画像の書き出し）。
//!
//! 集計は crate::ranking（よく掛けた曲）と crate::rewind（回数、カレンダー、記録）、画像用の集計は crate::export::rewind_image。ここは状態と画面の受け渡しだけを持つ。
//! ロックの中では値の出し入れだけをする（DB の読み取りと Host の呼び出しはロックの外）。

use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use serde_json::{json, Value};

use super::bundle::create_fresh_dir;
use super::input::{parse_session_key, session_key};
use super::json::sanitize;
use super::preview::parse_capture;
use super::{
    combined, fail, imported, origin_of, Application, Origin, Settings, TrackQuery, WindowKind,
};
use crate::capture::{Clip, Scale};
use crate::export::rewind_image::image_data;
use crate::keys::format_key;
use crate::logs;
use crate::model::{display_title, PlayedTime, PlayedTrack};
use crate::ranking::{
    heading, period_label, period_range, rank, ranking_text, season_year, years, PeriodRange,
    RankPeriod, Ranking,
};
use crate::rewind::{
    calendar_range, duration_text, rewind_with_delays, HeatmapUnit, NameCount, Play, Rewind,
};
use crate::settings::{
    clean_dj_name, HistorySource, RewindSources, RANKING_COUNTS, REWIND_BACKGROUNDS,
};
use crate::sync::lock;
use crate::timing::to_local;

fn software(source: HistorySource) -> &'static str {
    match source {
        HistorySource::Rekordbox => "rekordbox",
        HistorySource::Serato => "Serato",
        HistorySource::VirtualDj => "VirtualDJ",
        HistorySource::Traktor => "Traktor",
    }
}

fn read_error(reason: &str, source: Option<HistorySource>) -> Value {
    let mut error = fail(reason);
    if let Some(source) = source {
        error["failedSource"] = json!(software(source));
    }
    error
}

/// Rewind のウィンドウに出している内容。get_ranking で作り直す。
#[derive(Clone)]
pub(super) struct RankingState {
    ranking: Arc<Ranking>,
    rewind: Arc<Rewind>,
    period: RankPeriod,
    /// 集計したときのメインの履歴
    origin: Origin,
    /// Rewind で明示して選んだソフトと版。空ならメインと同じ履歴だけ
    selected: Vec<Origin>,
}

/// 画面が選ぶ期間。"recent"、4 桁の年（文字列か数値）。読めなければ直近 1 年
fn parse_period(options: &Value) -> RankPeriod {
    let year = match options.get("period") {
        Some(Value::String(text)) => {
            let digits = text.len() == 4 && text.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| text.parse::<i32>().ok()).flatten()
        }
        Some(Value::Number(number)) => number
            .as_i64()
            .filter(|year| (1000..=9999).contains(year))
            .and_then(|year| i32::try_from(year).ok()),
        _ => None,
    };
    year.map_or(RankPeriod::Recent, RankPeriod::Year)
}

fn period_id(period: &RankPeriod) -> String {
    match period {
        RankPeriod::Year(year) => year.to_string(),
        RankPeriod::Recent => "recent".to_string(),
    }
}

/// 1 つの期間の集計のもと
struct PeriodPlays {
    period: RankPeriod,
    range: PeriodRange,
    /// 期間に入る曲
    tracks: Vec<PlayedTrack>,
    /// 全期間の再生の記録。補正はソフトごとに異なる
    plays: Vec<(i64, Vec<Play>)>,
    years: Vec<i32>,
    breakdown: Vec<Value>,
    warnings: Vec<String>,
}

impl Application {
    /// Rewind のウィンドウを開く（開いていれば読み直す）。年末年始に開けたら、その年を開いたことを覚える
    /// （メインの画面の「Rewind 2026」の色を戻すため）。
    pub fn open_ranking(&self) -> Value {
        let serial = {
            let mut state = lock(&self.state);
            // 同じ URL を読み直させても WebView2 は再読み込みしないので、毎回変える
            state.ranking_serial += 1;
            state.ranking_serial
        };
        if !self.host.open_ranking(serial) {
            return fail("open_failed");
        }
        let settings = self.settings();
        let season = season_year(Utc::now(), &settings.display_time_zone);
        if season.is_some() && settings.rewind_seen_year != season {
            self.update_settings(|state| {
                state.settings.rewind_seen_year = season;
                Some(())
            });
        }
        json!({"ok": true})
    }

    /// get_status の `rewind`。`year` は年末年始に振り返る年（ほかの月は null）、`seen` はその年に一度開いたか。
    pub(super) fn rewind_status(settings: &Settings) -> Value {
        let year = season_year(Utc::now(), &settings.display_time_zone);
        json!({"year": year, "seen": year.is_some() && settings.rewind_seen_year == year})
    }

    /// メインの左の一覧の「Rewind」に付ける年。Rewind を開いたときに集計する履歴に、
    /// 振り返る年の曲があるときだけ返す。ほかのソフトの履歴も読むので、一覧とは別に呼ぶ
    pub fn get_rewind_year(&self) -> Value {
        let year = season_year(Utc::now(), &self.settings().display_time_zone)
            .filter(|&year| self.has_rewind_year(year));
        json!({"ok": true, "year": year})
    }

    /// Rewind を開いたときに集計する履歴（保存した選択）に、その年に始めた曲があるか
    pub fn has_rewind_year(&self, year: i32) -> bool {
        let settings = self.settings();
        let view = self.view();
        let Some(range) = period_range(
            &RankPeriod::Year(year),
            Utc::now(),
            &settings.display_time_zone,
        ) else {
            return false;
        };
        let sources = match (&view, &settings.rewind_sources) {
            // 取り込んだデータは、いつも単独で集計する
            (Origin::Bundle(_), _) | (_, RewindSources::Main) => Vec::new(),
            (_, RewindSources::All) => self.choices(),
            (_, RewindSources::Only(sources)) => {
                let available = self.choices();
                // 選んだソフトの履歴が 1 つでも無ければ、開いても集計できない（get_ranking と同じ）
                if sources.iter().any(|source| !available.contains(source)) {
                    return false;
                }
                sources.clone()
            }
        };
        let mut origins: Vec<_> = sources
            .into_iter()
            .map(|source| self.resolve_origin(origin_of(source)))
            .collect();
        if origins.is_empty() {
            origins.push(view.clone());
        }
        // 表示中の履歴は読めることが分かっているので、先に見る（見つかれば、ほかは読まない）
        origins.sort_by_key(|origin| !origin.same_as(&view));
        origins.iter().any(|origin| {
            let shift = TimeDelta::seconds(self.played_for(origin, &settings).seconds);
            let (Some(from), Some(to)) = (
                range.from.checked_add_signed(shift),
                range.to.checked_add_signed(shift),
            ) else {
                return false;
            };
            self.read_tracks(origin, &TrackQuery::Plays(from, to))
                .is_ok_and(|tracks| !tracks.is_empty())
        })
    }

    /// 初回は保存した選択（既定はすべて）。再集計で 1 つが消えても残りだけで集計しない。
    fn ranking_sources(
        &self,
        options: &Value,
        view: &Origin,
        available: &[HistorySource],
    ) -> Result<RewindSources, Value> {
        match options.get("sources") {
            None => Ok(RewindSources::Main),
            Some(value) if value == "saved" => {
                if matches!(view, Origin::Bundle(_)) {
                    return Ok(RewindSources::Main);
                }
                Ok(self.settings().rewind_sources)
            }
            Some(_) if matches!(view, Origin::Bundle(_)) => Err(fail("source_changed")),
            Some(value) => {
                let sources =
                    RewindSources::parse_list(value).ok_or_else(|| fail("bad_request"))?;
                if sources.len() == available.len() && sources.iter().all(|s| available.contains(s))
                {
                    Ok(RewindSources::All)
                } else {
                    Ok(RewindSources::Only(sources))
                }
            }
        }
    }

    /// 期間の曲と全期間の記録を読む。選んだソフトを読めなければ、部分的な合計は返さない。
    fn read_period(
        &self,
        inputs: &[(&Origin, PlayedTime)],
        period: RankPeriod,
        now: DateTime<Utc>,
        zone: &str,
        force: bool,
    ) -> Result<PeriodPlays, Value> {
        let range = period_range(&period, now, zone).ok_or_else(|| fail("bad_request"))?;
        let mut result = PeriodPlays {
            period,
            range,
            tracks: Vec::new(),
            plays: Vec::new(),
            years: Vec::new(),
            breakdown: Vec::new(),
            warnings: Vec::new(),
        };
        for &(origin, played) in inputs {
            // 月の一覧と同じく、補正後の開始時刻で期間を決める。
            let shift = TimeDelta::seconds(played.seconds);
            let from = range
                .from
                .checked_add_signed(shift)
                .ok_or_else(|| fail("bad_request"))?;
            let to = range
                .to
                .checked_add_signed(shift)
                .ok_or_else(|| fail("bad_request"))?;
            let mut read = self
                .read_tracks_and_plays(origin, &TrackQuery::Plays(from, to), force)
                .map_err(|why| read_error(why, origin.source()))?;
            if let Some(source) = origin.source() {
                let label = software(source);
                if let Some(warning) = played.warning() {
                    result.warnings.push(format!("{label} の{warning}"));
                }
                if read.skipped > 0 {
                    result.warnings.push(format!(
                        "{label} の読み取れなかった履歴を {} 件除きました。",
                        read.skipped
                    ));
                }
                result.breakdown.push(json!({
                    "source": source.as_str(), "label": label, "plays": read.tracks.len(),
                    "seconds": played.seconds, "timeSource": played.source.as_str(),
                    "skipped": read.skipped,
                }));
                if inputs.len() > 1 {
                    combined::prepare(
                        source,
                        played.seconds,
                        zone,
                        &mut read.tracks,
                        &mut read.plays,
                    );
                }
            }
            result
                .years
                .extend(years(&read.plays, played.seconds, zone));
            result.plays.push((played.seconds, read.plays));
            result.tracks.extend(read.tracks);
        }
        result.years.sort_unstable_by(|a, b| b.cmp(a));
        result.years.dedup();
        if inputs.len() > 1 {
            result.tracks.sort_by_key(|track| track.created_at_utc);
            combined::match_tracks(&mut result.tracks);
        }
        Ok(result)
    }

    /// 年末年始は振り返る年に、対象のいずれかの履歴があればその年から開く。
    fn read_wanted_period(
        &self,
        options: &Value,
        inputs: &[(&Origin, PlayedTime)],
        zone: &str,
    ) -> Result<PeriodPlays, Value> {
        let now = Utc::now();
        let mut force = options.get("refresh").and_then(Value::as_bool) == Some(true);
        let mut read =
            |period| self.read_period(inputs, period, now, zone, std::mem::take(&mut force));
        if options.get("period").and_then(Value::as_str) != Some("auto") {
            return read(parse_period(options));
        }
        if let Some(year) = season_year(now, zone) {
            let found = read(RankPeriod::Year(year))?;
            if found.years.contains(&year) {
                return Ok(found);
            }
        }
        read(RankPeriod::Recent)
    }

    /// 期間を集計して、画面に出す内容を返す。読み取りに失敗したときも対象を選び直せるようにする。
    pub fn get_ranking(&self, options: &Value) -> Value {
        let view = self.view();
        let available = if view.source().is_some() {
            self.choices()
        } else {
            Vec::new()
        };
        let mut response = self.ranking_request(options, &view, &available);
        response["histories"] = json!(available
            .iter()
            .map(|&source| { json!({"source":source.as_str(), "label":software(source)}) })
            .collect::<Vec<_>>());
        response["current"] = json!(view.source().map(HistorySource::as_str));
        sanitize(response)
    }

    fn ranking_request(
        &self,
        options: &Value,
        view: &Origin,
        available: &[HistorySource],
    ) -> Value {
        let remember = options.get("rememberSources") == Some(&Value::Bool(true));
        let choice = match self.ranking_sources(options, view, available) {
            Ok(choice) => choice,
            Err(reason) => return reason,
        };
        let sources = match &choice {
            RewindSources::Main => &[][..],
            RewindSources::All => available,
            RewindSources::Only(sources) => sources.as_slice(),
        };
        let mut response = self.get_ranking_impl(options, view, available, sources);
        if !sources.is_empty() {
            response["selectedSources"] =
                json!(sources.iter().map(|s| s.as_str()).collect::<Vec<_>>());
        }
        // ダイアログで確定し、集計もできたときだけ保存する。取り込んだデータでは変更しない。
        if remember && view.source().is_some() && response["ok"] == true {
            let saved = self.update_settings(|state| {
                state.settings.rewind_sources = choice;
                Some(())
            });
            response["saved"] = json!(matches!(saved, Some(((), true))));
        }
        response
    }

    fn get_ranking_impl(
        &self,
        options: &Value,
        view: &Origin,
        available: &[HistorySource],
        sources: &[HistorySource],
    ) -> Value {
        let settings = self.settings();
        let zone = settings.display_time_zone.as_str();
        for &source in sources {
            if !available.contains(&source) {
                return read_error("history_missing", Some(source));
            }
        }
        // 選んだ順で同時刻の並びや表記が変わらないようにする。
        let selected: Vec<_> = available
            .iter()
            .filter(|source| sources.contains(source))
            .map(|&source| self.resolve_origin(origin_of(source)))
            .collect();
        let origins = if selected.is_empty() {
            std::slice::from_ref(view)
        } else {
            selected.as_slice()
        };
        if options.get("refresh").and_then(Value::as_bool) == Some(true) {
            for origin in origins {
                self.refresh_file_delay(origin);
            }
        }
        let inputs: Vec<_> = origins
            .iter()
            .map(|origin| (origin, self.played_for(origin, &settings)))
            .collect();
        let PeriodPlays {
            period,
            range,
            tracks,
            plays,
            years,
            breakdown,
            warnings,
        } = match self.read_wanted_period(options, &inputs, zone) {
            Ok(read) => read,
            Err(error) => return error,
        };
        // 複数なら prepare が期間の曲を補正済み。活動歴は記録時刻を保ったまま、個別の秒数を渡す。
        let seconds = if inputs.len() == 1 {
            inputs[0].1.seconds
        } else {
            0
        };
        let ranking = rank(&tracks, range, seconds, zone);
        let rewind = rewind_with_delays(
            plays
                .iter()
                .flat_map(|(delay, rows)| rows.iter().map(move |play| (play, *delay))),
            &tracks,
            &period,
            range,
            seconds,
            zone,
        );
        let (source, dj_name) = match view {
            Origin::Bundle(bundle) => (
                imported::status_json(bundle)["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                bundle
                    .dj_name
                    .clone()
                    .unwrap_or_else(|| settings.dj_name.clone()),
            ),
            _ => {
                let names = origins
                    .iter()
                    .filter_map(Origin::source)
                    .map(software)
                    .collect::<Vec<_>>();
                (
                    format!("{} の履歴", names.join("・")),
                    settings.dj_name.clone(),
                )
            }
        };
        let ranking_state = RankingState {
            ranking: Arc::new(ranking),
            rewind: Arc::new(rewind),
            period,
            origin: view.clone(),
            selected,
        };
        let ranking = &ranking_state.ranking;
        let entries: Vec<Value> = ranking
            .entries
            .iter()
            .map(|entry| {
                let track = &entry.track;
                json!({
                    "rank": entry.rank,
                    "title": display_title(track),
                    "artist": track.artist,
                    "album": track.album,
                    "bpm": track.bpm,
                    "key": track
                        .key
                        .as_deref()
                        .map(|key| format_key(Some(key), &settings.key_notation)),
                    "sets": entry.sets,
                    "plays": entry.plays,
                    "lastDate": to_local(entry.last_start, zone).format("%Y-%m-%d").to_string(),
                    "dateAdded": track.date_added,
                })
            })
            .collect();
        let response = json!({
            "ok": true,
            "years": years,
            "breakdown": breakdown,
            "period": period_id(&period),
            "heading": heading(&ranking.range, &period),
            "periodLabel": period_label(&ranking.range),
            "source": source,
            "fromBundle": matches!(ranking_state.origin, Origin::Bundle(_)),
            "setCount": ranking.set_count,
            "playCount": ranking.play_count,
            "trackCount": ranking.entries.len(),
            "entries": entries,
            "rewind": rewind_json(
                &ranking_state.rewind,
                &period,
                calendar_range(&ranking.range, Utc::now(), zone),
                ranking_state.selected.len() > 1,
            ),
            "art": image_data(ranking, &ranking_state.rewind, &dj_name),
            "scene": settings.rewind_background,
            "count": settings.ranking_count,
            "counts": RANKING_COUNTS,
            "heatmap": settings.rewind_heatmap.as_str(),
            "djs": settings.rewind_djs,
            "warnings": warnings,
        });
        lock(&self.state).ranking = Some(ranking_state);
        response
    }

    /// カレンダーの日を押したとき、その日の履歴をメインの画面で開く。
    /// key は get_ranking が日ごとに渡したものだけを受ける。
    pub fn open_ranking_day(&self, key: &Value) -> Value {
        let (valid, history_id) = parse_session_key(key);
        if !valid {
            return fail("bad_request");
        }
        let Some(state) = lock(&self.state).ranking.clone() else {
            return fail("no_ranking");
        };
        if !state
            .rewind
            .days
            .iter()
            .any(|day| day.history_id == history_id)
        {
            return fail("bad_request");
        }
        let view = self.view();
        let mut key = session_key(history_id.as_deref());
        let source = if state.selected.is_empty() {
            // メインに合わせた集計は、別の履歴を開いていたら読み直す。
            if !state.origin.same_as(&view) {
                return fail("source_changed");
            }
            None
        } else {
            if matches!(view, Origin::Bundle(_)) {
                return fail("source_changed");
            }
            let origin = if state.selected.len() == 1 {
                &state.selected[0]
            } else {
                let Some((source, original)) = history_id.as_deref().and_then(combined::target)
                else {
                    return fail("bad_request");
                };
                key = original;
                let Some(origin) = state
                    .selected
                    .iter()
                    .find(|item| item.source() == Some(source))
                else {
                    return fail("bad_request");
                };
                origin
            };
            // Traktor の版が変わった後に同名の別の履歴を開かない。
            if !origin.same_as(&self.resolve_origin(origin.clone())) {
                return fail("source_changed");
            }
            origin.source().map(HistorySource::as_str)
        };
        if !self.host.show_session(&key, source) {
            return fail("open_failed");
        }
        json!({"ok": true})
    }

    /// 画像とテキストの設定だけを保存する。曲の読み直しや再集計は不要。
    pub fn update_ranking_layout(&self, options: &Value) -> Value {
        let Some(options) = options.as_object() else {
            return fail("bad_request");
        };
        if let Some(name) = options.get("djName") {
            // 「設定にも保存する」を選んだときだけ、ほかの設定とは別に受け取る。
            if options.len() != 1 {
                return fail("bad_request");
            }
            let Some(name) = name.as_str().map(clean_dj_name).filter(|s| !s.is_empty()) else {
                return fail("bad_request");
            };
            return self.remember_ranking_dj(name);
        }
        if options
            .keys()
            .any(|k| !matches!(k.as_str(), "scene" | "heatmap" | "djs" | "count"))
        {
            return fail("bad_request");
        }
        let scene = match options.get("scene") {
            None | Some(Value::Null) => None,
            Some(Value::String(name)) if REWIND_BACKGROUNDS.contains(&name.as_str()) => Some(name),
            _ => return fail("bad_request"),
        };
        let count = match options.get("count") {
            None | Some(Value::Null) => None,
            Some(value) => match value
                .as_i64()
                .filter(|count| RANKING_COUNTS.contains(count))
            {
                Some(count) => Some(count),
                None => return fail("bad_request"),
            },
        };
        let heatmap = match options.get("heatmap") {
            None | Some(Value::Null) => None,
            Some(value) => match value.as_str().and_then(HeatmapUnit::parse) {
                Some(unit) => Some(unit),
                None => return fail("bad_request"),
            },
        };
        let djs = match options.get("djs") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(shown)) => Some(*shown),
            _ => return fail("bad_request"),
        };
        let outcome = self.update_settings(|state| {
            state.ranking.as_ref()?;
            if let Some(name) = scene {
                state.settings.rewind_background = name.clone();
            }
            if let Some(count) = count {
                state.settings.ranking_count = count;
            }
            if let Some(unit) = heatmap {
                state.settings.rewind_heatmap = unit;
            }
            if let Some(shown) = djs {
                state.settings.rewind_djs = shown;
            }
            Some(())
        });
        let Some(((), saved)) = outcome else {
            return fail("no_ranking");
        };
        let settings = self.settings();
        json!({
            "ok": true,
            "scene": settings.rewind_background,
            "count": settings.ranking_count,
            "heatmap": settings.rewind_heatmap.as_str(),
            "djs": settings.rewind_djs,
            "saved": saved,
        })
    }

    /// 自分の履歴の、未設定の名前だけを補う。入力中にメイン画面で設定した名前は上書きしない。
    fn remember_ranking_dj(&self, name: String) -> Value {
        let mut reason = "no_ranking";
        let outcome = self.update_settings(|state| {
            let ranking = state.ranking.as_ref()?;
            if matches!(ranking.origin, Origin::Bundle(_)) {
                reason = "bad_request";
                return None;
            }
            if !state.settings.dj_name.is_empty() && state.settings.dj_name != name {
                reason = "dj_name_changed";
                return None;
            }
            state.settings.dj_name.clone_from(&name);
            Some(())
        });
        match outcome {
            Some(((), saved)) => json!({"ok": true, "djName": name, "saved": saved}),
            None => fail(reason),
        }
    }

    /// 上位の曲をテキストにしてクリップボードへ入れる。
    pub fn copy_ranking_text(&self) -> Value {
        let Some(ranking_state) = lock(&self.state).ranking.clone() else {
            return fail("no_ranking");
        };
        let count = usize::try_from(self.settings().ranking_count).unwrap_or(0);
        let text = ranking_text(&ranking_state.ranking, &ranking_state.period, count);
        if self.host.copy_text(&text).is_err() {
            logs::failure("ranking.copy", Some("OSError"));
            return fail("clipboard");
        }
        let shown = count.min(ranking_state.ranking.entries.len());
        json!({"ok": true, "count": shown})
    }

    pub fn save_ranking_image(&self, options: &Value) -> Value {
        let capture = match self.ranking_capture(options) {
            Ok(capture) => capture,
            Err(reason) => return fail(reason),
        };
        let result = match capture.target {
            Target::Set => self.save_ranking_set(&capture),
            Target::Image(part) => self.shoot_ranking(&capture, part).and_then(|png| {
                let name = if part == 0 {
                    format!("{}.png", capture.base)
                } else {
                    format!("{}_{part:02}.png", capture.base)
                };
                self.save_to_chosen_path(
                    WindowKind::Ranking,
                    &name,
                    "png",
                    &png,
                    "ranking.save_image",
                )
            }),
        };
        match result {
            Ok(path) => json!({"ok": true, "path": path, "warnings": []}),
            Err(reason) => fail(reason),
        }
    }

    /// いったん 3 枚とも撮り終え、すべて成功したときだけ新しいフォルダに書く。
    fn save_ranking_set(&self, capture: &RankingCapture) -> Result<String, &'static str> {
        let directory = lock(&self.state).last_save_dir.clone();
        let parent = self
            .host
            .ask_folder(
                WindowKind::Ranking,
                &directory,
                "Rewind の 3 枚を保存する場所を選択",
            )
            .filter(|path| !path.is_empty())
            .ok_or("cancelled")?;
        let mut images = Vec::with_capacity(3);
        for i in 1..=3 {
            images.push(self.shoot_ranking(capture, i)?);
        }
        let folder =
            write_ranking_set(Path::new(&parent), &capture.base, &images).map_err(|_| {
                logs::failure("ranking.save_set", Some("OSError"));
                "write_failed"
            })?;
        lock(&self.state).last_save_dir = parent;
        Ok(folder.to_string_lossy().into_owned())
    }

    pub fn copy_ranking_image(&self, options: &Value) -> Value {
        let png = match self
            .ranking_capture(options)
            .and_then(|capture| match capture.target {
                Target::Image(part) => self.shoot_ranking(&capture, part),
                Target::Set => Err("bad_request"),
            }) {
            Ok(png) => png,
            Err(reason) => return fail(reason),
        };
        if self.host.copy_image(&png).is_err() {
            logs::failure("ranking.copy_image", Some("OSError"));
            return fail("clipboard");
        }
        json!({"ok": true, "warnings": []})
    }

    /// 撮影の前に見た目を止め（true）、撮影と後片付けの後に戻す（false）
    pub fn freeze_ranking(&self, frozen: &Value) -> Value {
        let Some(frozen) = frozen.as_bool() else {
            return fail("bad_request");
        };
        self.host.freeze(WindowKind::Ranking, frozen);
        json!({"ok": true})
    }

    /// 全景を基準にして 1 枚分を切り出す。画面の表示倍率や選択中の画像には依存しない。
    fn ranking_capture(&self, options: &Value) -> Result<RankingCapture, &'static str> {
        let state = lock(&self.state).ranking.clone();
        let Some(state) = state.filter(|_| self.host.ranking_is_open()) else {
            return Err("no_ranking");
        };
        let (clip, scale) = parse_capture(options)?;
        // 1 枚 1080 × 1620 px。表示倍率は WebView2 の拡大率の補正にだけ使う。
        if scale.output != 1.0 || clip.width < 3.0 {
            return Err("bad_request");
        }
        let target = match options.get("part") {
            None => Target::Image(0),
            Some(Value::String(name)) if name == "set" => Target::Set,
            Some(value) => match value.as_u64() {
                Some(index @ 0..=3) => Target::Image(index as u8),
                _ => return Err("bad_request"),
            },
        };
        let base = match state.period {
            RankPeriod::Year(year) => format!("rewind_{year}"),
            RankPeriod::Recent => format!(
                "rewind_recent_{}",
                state.ranking.range.last_day.format("%Y%m%d")
            ),
        };
        Ok(RankingCapture {
            clip,
            scale,
            base,
            target,
        })
    }

    fn shoot_ranking(&self, capture: &RankingCapture, part: u8) -> Result<Vec<u8>, &'static str> {
        let mut clip = capture.clip;
        if part != 0 {
            clip.width /= 3.0;
            clip.x += f64::from(part - 1) * clip.width;
        }
        self.host
            .capture(WindowKind::Ranking, clip, capture.scale)
            .map_err(|_| {
                logs::failure("ranking.capture", Some("CaptureError"));
                "capture_failed"
            })
    }
}

#[derive(Clone, Copy)]
enum Target {
    /// 0 は全景、1〜3 は個別の画像。
    Image(u8),
    Set,
}

struct RankingCapture {
    clip: Clip,
    scale: Scale,
    base: String,
    target: Target,
}

/// 保存先は選んだフォルダの中の未使用名に限定。失敗時にも今回作ったファイルだけを消す。
fn write_ranking_set(
    parent: &Path,
    base: &str,
    images: &[Vec<u8>],
) -> std::io::Result<std::path::PathBuf> {
    let folder = create_fresh_dir(parent, base)?;
    let mut created = Vec::new();
    let result = images.iter().enumerate().try_for_each(|(i, bytes)| {
        let path = folder.join(format!("{base}_{:02}.png", i + 1));
        let mut file = fs::File::create_new(&path)?;
        created.push(path);
        file.write_all(bytes)
    });
    if let Err(error) = result {
        for file in created {
            let _ = fs::remove_file(file);
        }
        let _ = fs::remove_dir(&folder);
        return Err(error);
    }
    Ok(folder)
}

/// Rewind の見出し
fn rewind_heading(period: &RankPeriod) -> String {
    match period {
        RankPeriod::Year(year) => format!("Rewind {year}"),
        RankPeriod::Recent => "Rewind 直近 1 年".to_string(),
    }
}

/// 画面の「まとめ」に出す内容。長さは文字（time）でも渡し、書き方を画像とそろえる
fn rewind_json(
    rewind: &Rewind,
    period: &RankPeriod,
    calendar: (NaiveDate, NaiveDate),
    combined: bool,
) -> Value {
    let date = |day: NaiveDate| day.format("%Y-%m-%d").to_string();
    let names = |list: &[NameCount]| -> Vec<Value> {
        list.iter()
            .map(|entry| json!({"rank": entry.rank, "name": entry.name, "songs": entry.songs}))
            .collect()
    };
    let days: Vec<Value> = rewind
        .days
        .iter()
        .map(|day| {
            let opens = if combined {
                day.history_id
                    .as_deref()
                    .and_then(combined::target)
                    .map(|(source, _)| software(source))
            } else {
                None
            };
            json!({
                "opens": opens,
                "date": date(day.date),
                "level": day.level(),
                "djs": day.djs,
                "time": duration_text(day.seconds),
                "songs": day.songs,
                "key": session_key(day.history_id.as_deref()),
            })
        })
        .collect();
    let records = &rewind.records;
    json!({
        "heading": rewind_heading(period),
        "djs": rewind.djs,
        "time": duration_text(rewind.seconds),
        "songs": rewind.songs,
        "djDays": rewind.dj_days,
        "previous": rewind.previous.map(|(djs, seconds)| json!({
            "label": match period {
                RankPeriod::Year(year) => format!("{} 年", year - 1),
                RankPeriod::Recent => "その前の 1 年".to_string(),
            },
            "djs": djs,
            "time": duration_text(seconds),
        })),
        "calendar": {"first": date(calendar.0), "last": date(calendar.1), "days": days},
        "artists": names(&rewind.artists),
        "records": {
            "longest": records.longest.map(|(seconds, day)| {
                json!({"time": duration_text(seconds), "date": date(day)})
            }),
            "mostSongs": records.most_songs.map(|(songs, day)| {
                json!({"songs": songs, "date": date(day)})
            }),
            "month": records.month.map(|(year, month, djs)| {
                json!({"year": year, "month": month, "djs": djs})
            }),
            "weekday": records.weekday.map(|(weekday, djs)| {
                json!({"weekday": weekday, "djs": djs})
            }),
            "streak": records.streak.map(|(weeks, first, last)| {
                json!({"weeks": weeks, "first": date(first), "last": date(last)})
            }),
        },
        "career": rewind.career.as_ref().map(|career| json!({
            "first": date(career.first_day),
            "djs": career.djs,
            "time": duration_text(career.seconds),
            "years": career
                .years
                .iter()
                .map(|total| json!({
                    "year": total.year,
                    "djs": total.djs,
                    "time": duration_text(total.seconds),
                }))
                .collect::<Vec<Value>>(),
        })),
    })
}
