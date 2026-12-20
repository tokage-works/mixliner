//! よく掛けた曲のウィンドウから呼ばれる処理（集計、テンプレートの選択、テキストと画像の書き出し）。
//!
//! 集計は crate::ranking、HTML は crate::export::ranking。ここは状態と画面の受け渡しだけを持つ。
//! ロックの中では値の出し入れだけをする（DB の読み取りと Host の呼び出しはロックの外）。

use std::sync::{Arc, OnceLock};

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{json, Value};

use super::json::sanitize;
use super::preview::{parse_capture, Shot};
use super::{fail, imported, Application, Origin, Settings, TrackQuery, WindowKind};
use crate::export::ranking::{render_ranking, template_label, template_width};
use crate::keys::format_key;
use crate::logs;
use crate::model::display_title;
use crate::ranking::{
    heading, period_label, period_range, rank, ranking_text, years, RankPeriod, Ranking,
};
use crate::settings::RANKING_COUNTS;
use crate::sync::lock;
use crate::templates::bundled_ranking;
use crate::timing::to_local;

/// 既定のテンプレート。設定の名前が同梱に無いときに使う
const DEFAULT_TEMPLATE: &str = "chart";
/// 画面に出す「rekordbox の履歴」の名前
const DB_SOURCE: &str = "rekordbox の履歴";

/// よく掛けた曲のウィンドウに出している内容。get_ranking で作り直す。
#[derive(Clone)]
pub(super) struct RankingState {
    ranking: Arc<Ranking>,
    period: RankPeriod,
    /// 数えた曲の出どころ（アートワークの読み先を決める）
    origin: Origin,
    dj_name: String,
}

/// 同梱のランキングのテンプレート（名前、中身）。改行は LF にそろえてある
fn templates() -> &'static [(&'static str, String)] {
    static CACHE: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    CACHE.get_or_init(bundled_ranking)
}

/// 名前のテンプレート。同梱に無ければ既定、それも無ければ先頭
fn template_by_name(name: &str) -> Option<(&'static str, &'static str)> {
    let list = templates();
    list.iter()
        .find(|(candidate, _)| *candidate == name)
        .or_else(|| {
            list.iter()
                .find(|(candidate, _)| *candidate == DEFAULT_TEMPLATE)
        })
        .or_else(|| list.first())
        .map(|(name, text)| (*name, text.as_str()))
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
    /// よく掛けた曲のウィンドウを開く（開いていれば読み直す）。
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
        let (tracks, sessions) =
            match self.read_tracks_and_sessions(&view, &TrackQuery::Range(from, to)) {
                Ok(read) => read,
                Err(reason) => return fail(reason),
            };
        let ranking = rank(&tracks, range, played.seconds, zone);
        let year_list = years(&sessions, played.seconds, zone);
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
                    "isNew": entry.is_new,
                })
            })
            .collect();
        let template_list: Vec<Value> = templates()
            .iter()
            .map(|(name, text)| {
                json!({"name": name, "label": template_label(text).unwrap_or_else(|| name.to_string())})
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
            "templates": template_list,
            "template": rendered.template,
            "count": settings.ranking_count,
            "counts": RANKING_COUNTS,
            "html": rendered.html,
            "width": rendered.width,
            "warnings": [],
        });
        lock(&self.state).ranking = Some(ranking_state);
        response
    }

    /// テンプレートと件数を選ぶ。設定に保存し、今の集計を描き直した HTML を返す。
    /// `{template}`、`{count}` のどちらか、または両方。
    pub fn update_ranking_layout(&self, options: &Value) -> Value {
        let Some(options) = options.as_object() else {
            return fail("bad_request");
        };
        let template = match options.get("template") {
            None | Some(Value::Null) => None,
            Some(Value::String(name)) if templates().iter().any(|(known, _)| known == name) => {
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
        let outcome = self.update_settings(|state| {
            state.ranking.as_ref()?;
            if let Some(name) = &template {
                state.settings.ranking_template = name.clone();
            }
            if let Some(count) = count {
                state.settings.ranking_count = count;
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
        let file_name = match state.period {
            RankPeriod::Year(year) => format!("ranking_{year}.png"),
            RankPeriod::Recent => {
                let zone = self.settings().display_time_zone;
                let today: DateTime<Utc> = Utc::now();
                format!(
                    "ranking_recent_{}.png",
                    to_local(today, &zone).format("%Y%m%d")
                )
            }
        };
        Ok(Shot { png, file_name })
    }

    /// 集計を、設定のテンプレートと件数で HTML にする。
    fn render_ranking_state(
        &self,
        state: &RankingState,
        settings: &Settings,
    ) -> Result<RenderedRanking, &'static str> {
        let (name, text) =
            template_by_name(&settings.ranking_template).ok_or("template_missing")?;
        let loader = self.artwork_for(&state.origin);
        let artwork = |path: Option<&str>| loader.data_uri(path);
        let count = usize::try_from(settings.ranking_count).unwrap_or(0);
        let html = render_ranking(
            text,
            &state.ranking,
            &state.period,
            count,
            &settings.key_notation,
            &state.dj_name,
            Some(&artwork),
        );
        Ok(RenderedRanking {
            html,
            width: template_width(text),
            template: name,
        })
    }
}

struct RenderedRanking {
    html: String,
    width: i64,
    template: &'static str,
}
