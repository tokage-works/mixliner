//! Rewind（1 年のまとめ）のウィンドウから呼ばれる処理（集計、テンプレートの選択、テキストと画像の書き出し）。
//!
//! 集計は crate::ranking（よく掛けた曲）と crate::rewind（回数、カレンダー、記録）、画像の HTML は crate::export::rewind_image。ここは状態と画面の受け渡しだけを持つ。
//! ロックの中では値の出し入れだけをする（DB の読み取りと Host の呼び出しはロックの外）。

use std::sync::{Arc, OnceLock};

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use serde_json::{json, Value};

use super::input::{parse_session_key, session_key};
use super::json::sanitize;
use super::preview::{parse_capture, Shot};
use super::{fail, imported, Application, Origin, Settings, TrackQuery, WindowKind};
use crate::export::rewind_image::{
    render_rewind_image, template_label, template_width, ImageInput, ImageOptions, DESIGNS,
};
use crate::keys::format_key;
use crate::logs;
use crate::model::display_title;
use crate::ranking::{
    heading, period_label, period_range, rank, ranking_text, years, RankPeriod, Ranking,
};
use crate::rewind::{calendar_range, duration_text, rewind, HeatmapUnit, NameCount, Rewind};
use crate::settings::RANKING_COUNTS;
use crate::sync::lock;
use crate::templates::bundled_rewind;
use crate::timing::to_local;

/// 既定のテンプレート。設定の名前が同梱に無いときに使う
const DEFAULT_TEMPLATE: &str = DESIGNS[0];
/// 画面に出す「rekordbox の履歴」の名前
const DB_SOURCE: &str = "rekordbox の履歴";

/// Rewind のウィンドウに出している内容。get_ranking で作り直す。
#[derive(Clone)]
pub(super) struct RankingState {
    ranking: Arc<Ranking>,
    rewind: Arc<Rewind>,
    period: RankPeriod,
    /// 数えた曲の出どころ（カレンダーから開く履歴が、メインに出ているかを確かめる）
    origin: Origin,
    dj_name: String,
}

/// 画像のテンプレート
struct Template {
    name: &'static str,
    /// 改行は LF にそろえてある
    text: String,
}

/// 同梱のテンプレート。選ぶ欄に出す順
fn templates() -> &'static [Template] {
    static CACHE: OnceLock<Vec<Template>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mut designs = bundled_rewind();
        designs.sort_by_key(|(name, _)| DESIGNS.iter().position(|design| design == name));
        designs
            .into_iter()
            .map(|(name, text)| Template { name, text })
            .collect()
    })
}

/// 名前のテンプレート。同梱に無ければ既定、それも無ければ先頭
fn template_by_name(name: &str) -> Option<&'static Template> {
    let find = |name: &str| templates().iter().find(|template| template.name == name);
    find(name)
        .or_else(|| find(DEFAULT_TEMPLATE))
        .or_else(|| templates().first())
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

impl Application {
    /// Rewind のウィンドウを開く（開いていれば読み直す）。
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
        json!({"ok": true})
    }

    /// 期間を集計して、画面に出す内容を返す。今の出どころ（DB か、読み込んだデータ）で数える。
    pub fn get_ranking(&self, options: &Value) -> Value {
        sanitize(self.get_ranking_impl(options))
    }

    fn get_ranking_impl(&self, options: &Value) -> Value {
        let period = parse_period(options);
        let settings = self.settings();
        let zone = settings.display_time_zone.as_str();
        let view = self.view();
        let played = self.played_for(&view, &settings);
        let Some(range) = period_range(&period, Utc::now(), zone) else {
            return fail("bad_request");
        };
        // 開始時刻（記録時刻 − 再生時間設定）が期間に入る曲。月の一覧（track_query の month）と同じずらし方
        let shift = TimeDelta::seconds(played.seconds);
        let (Some(from), Some(to)) = (
            range.from.checked_add_signed(shift),
            range.to.checked_add_signed(shift),
        ) else {
            return fail("bad_request");
        };
        let (tracks, plays) = match self.read_tracks_and_plays(&view, &TrackQuery::Plays(from, to))
        {
            Ok(read) => read,
            Err(reason) => return fail(reason),
        };
        let ranking = rank(&tracks, range, played.seconds, zone);
        let rewind = rewind(&plays, &tracks, &period, range, played.seconds, zone);
        let year_list = years(&plays, played.seconds, zone);
        let (source, dj_name) = match &view {
            Origin::Db => (DB_SOURCE.to_string(), settings.dj_name.clone()),
            Origin::Bundle(bundle) => (
                imported::status_json(bundle)["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                // 読み込んだデータは、書き出したときの DJ 名を使う
                bundle
                    .dj_name
                    .clone()
                    .unwrap_or_else(|| settings.dj_name.clone()),
            ),
        };
        let ranking_state = RankingState {
            ranking: Arc::new(ranking),
            rewind: Arc::new(rewind),
            period,
            origin: view,
            dj_name,
        };
        let rendered = match self.render_ranking_state(&ranking_state, &settings) {
            Ok(rendered) => rendered,
            Err(reason) => return fail(reason),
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
        let template_list: Vec<Value> = templates()
            .iter()
            .map(|template| {
                let label = template_label(&template.text);
                json!({
                    "name": template.name,
                    "label": label.unwrap_or_else(|| template.name.to_string()),
                })
            })
            .collect();
        let response = json!({
            "ok": true,
            "years": year_list,
            "period": period_id(&period),
            "heading": heading(&ranking.range, &period),
            "periodLabel": period_label(&ranking.range),
            "source": source,
            "setCount": ranking.set_count,
            "playCount": ranking.play_count,
            "trackCount": ranking.entries.len(),
            "entries": entries,
            "rewind": rewind_json(
                &ranking_state.rewind,
                &period,
                calendar_range(&ranking.range, Utc::now(), zone),
            ),
            "templates": template_list,
            "template": rendered.template,
            "count": settings.ranking_count,
            "counts": RANKING_COUNTS,
            "heatmap": settings.rewind_heatmap.as_str(),
            "djs": settings.rewind_djs,
            "note": rendered.note,
            "html": rendered.html,
            "width": rendered.width,
            "warnings": [],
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
        // メインで別のデータに切り替えていたら、同じ履歴は無い
        let same = match (&state.origin, &self.view()) {
            (Origin::Db, Origin::Db) => true,
            (Origin::Bundle(shown), Origin::Bundle(current)) => Arc::ptr_eq(shown, current),
            _ => false,
        };
        if !same {
            return fail("source_changed");
        }
        if !self.host.show_session(&session_key(history_id.as_deref())) {
            return fail("open_failed");
        }
        json!({"ok": true})
    }

    /// 画像のテンプレートなどを選ぶ。設定に保存し、今の集計を描き直した HTML を返す。
    /// `{template}`、`{count}`、`{heatmap}`、`{djs}` のうち、変えるものだけを受ける。
    pub fn update_ranking_layout(&self, options: &Value) -> Value {
        let Some(options) = options.as_object() else {
            return fail("bad_request");
        };
        let template = match options.get("template") {
            None | Some(Value::Null) => None,
            Some(Value::String(name)) if templates().iter().any(|known| known.name == name) => {
                Some(name.clone())
            }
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
            if let Some(name) = &template {
                state.settings.ranking_template = name.clone();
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
        let Some(ranking_state) = lock(&self.state).ranking.clone() else {
            return fail("no_ranking");
        };
        let settings = self.settings();
        let rendered = match self.render_ranking_state(&ranking_state, &settings) {
            Ok(rendered) => rendered,
            Err(reason) => return fail(reason),
        };
        sanitize(json!({
            "ok": true,
            "template": rendered.template,
            "count": settings.ranking_count,
            "heatmap": settings.rewind_heatmap.as_str(),
            "djs": settings.rewind_djs,
            "note": rendered.note,
            "html": rendered.html,
            "width": rendered.width,
            "saved": saved,
        }))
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
        let shot = match self.shoot_ranking(options) {
            Ok(shot) => shot,
            Err(reason) => return fail(reason),
        };
        let path = match self.save_to_chosen_path(
            WindowKind::Ranking,
            &shot.file_name,
            "png",
            &shot.png,
            "ranking.save_image",
        ) {
            Ok(path) => path,
            Err(reason) => return fail(reason),
        };
        json!({"ok": true, "path": path, "warnings": []})
    }

    pub fn copy_ranking_image(&self, options: &Value) -> Value {
        let shot = match self.shoot_ranking(options) {
            Ok(shot) => shot,
            Err(reason) => return fail(reason),
        };
        if self.host.copy_image(&shot.png).is_err() {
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

    /// 画面が渡した範囲を撮る（検査は preview と同じ）。
    fn shoot_ranking(&self, options: &Value) -> Result<Shot, &'static str> {
        let state = lock(&self.state).ranking.clone();
        let Some(state) = state.filter(|_| self.host.ranking_is_open()) else {
            return Err("no_ranking");
        };
        let (clip, scale) = parse_capture(options)?;
        let png = match self.host.capture(WindowKind::Ranking, clip, scale) {
            Ok(png) => png,
            Err(_) => {
                logs::failure("ranking.capture", Some("CaptureError"));
                return Err("capture_failed");
            }
        };
        let settings = self.settings();
        let file_name = match state.period {
            RankPeriod::Year(year) => format!("rewind_{year}.png"),
            RankPeriod::Recent => {
                let zone = settings.display_time_zone;
                let today: DateTime<Utc> = Utc::now();
                format!(
                    "rewind_recent_{}.png",
                    to_local(today, &zone).format("%Y%m%d")
                )
            }
        };
        Ok(Shot { png, file_name })
    }

    /// 集計を、設定のテンプレートで画像の HTML にする。
    fn render_ranking_state(
        &self,
        state: &RankingState,
        settings: &Settings,
    ) -> Result<RenderedRanking, &'static str> {
        let template = template_by_name(&settings.ranking_template).ok_or("template_missing")?;
        let text = template.text.as_str();
        let input = ImageInput {
            ranking: &state.ranking,
            rewind: &state.rewind,
            period: state.period,
            today: to_local(Utc::now(), &settings.display_time_zone).date_naive(),
            dj_name: &state.dj_name,
            options: ImageOptions {
                heatmap: settings.rewind_heatmap,
                djs: settings.rewind_djs,
            },
        };
        let image = render_rewind_image(template.name, text, &input).ok_or("template_missing")?;
        Ok(RenderedRanking {
            html: image.html,
            note: image.note,
            width: template_width(text),
            template: template.name,
        })
    }
}

/// Rewind の見出し
fn rewind_heading(period: &RankPeriod) -> String {
    match period {
        RankPeriod::Year(year) => format!("Rewind {year}"),
        RankPeriod::Recent => "Rewind 直近 1 年".to_string(),
    }
}

/// 画面の「まとめ」に出す内容。長さは文字（time）でも渡し、書き方を画像とそろえる
fn rewind_json(rewind: &Rewind, period: &RankPeriod, calendar: (NaiveDate, NaiveDate)) -> Value {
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
            json!({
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

struct RenderedRanking {
    html: String,
    /// 画像について、画面に出す一言
    note: Option<String>,
    width: i64,
    template: &'static str,
}
