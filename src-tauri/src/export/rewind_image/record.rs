//! 図案「レコード」：掛けた曲を、BPM の速い順に外から内へ 1 本の溝に並べた盤。
//!
//! 曲が多くても少なくても盤は埋まる（1 曲の線の長さと太さが変わるだけ）。色は BPM で決め、誰の盤でも同じ BPM は同じ色。

use std::f64::consts::{PI, TAU};

use super::{number, song_rows, spans, ImageInput, Page, Slots};

/// BPM と色の目盛り。暗い青から明るい黄へ、明るさも順に上がる。範囲の外は端の色
const SCALE: [(f64, [u8; 3]); 7] = [
    (85.0, [0x46, 0x57, 0xd6]),
    (112.0, [0x7d, 0x5a, 0xe0]),
    (120.0, [0xb9, 0x5a, 0xd0]),
    (125.0, [0xe2, 0x60, 0x9c]),
    (130.0, [0xf5, 0x80, 0x6a]),
    (140.0, [0xf9, 0xa9, 0x57]),
    (174.0, [0xff, 0xe0, 0x8a]),
];
/// BPM の分からない曲
const UNKNOWN: &str = "#5d6572";
/// どの曲の BPM も分からないとき
const PLAIN: &str = "#e8a84a";

/// 溝の外と内の半径（盤は 1000×1000）
const OUTER: f64 = 472.0;
const INNER: f64 = 208.0;
const AREA: f64 = PI * (OUTER * OUTER - INNER * INNER);
/// 溝の間隔の上限
const PITCH_MAX: f64 = 24.0;
/// 1 曲の線は、溝の間隔の 2 倍以上の長さにする
const LENGTH_MIN: f64 = 2.0;
const SONGS_SHOWN: usize = 8;
const ARTISTS_SHOWN: usize = 12;

fn color(bpm: f64) -> String {
    let bpm = bpm.round().clamp(SCALE[0].0, SCALE[SCALE.len() - 1].0);
    let index = SCALE
        .windows(2)
        .position(|pair| bpm <= pair[1].0)
        .unwrap_or(SCALE.len() - 2);
    let ((low, from), (high, to)) = (SCALE[index], SCALE[index + 1]);
    let rate = (bpm - low) / (high - low);
    let [r, g, b] = [0, 1, 2].map(|i| {
        let (from, to) = (f64::from(from[i]), f64::from(to[i]));
        (from + (to - from) * rate).round() as u8
    });
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// 外から内へ渦を巻く溝
struct Groove {
    pitch: f64,
}

impl Groove {
    fn length(&self) -> f64 {
        AREA / self.pitch
    }

    /// 外の端から進んだ長さの所の、半径と角度
    fn at(&self, distance: f64) -> (f64, f64) {
        let radius = (OUTER * OUTER - distance * self.pitch / PI).max(0.0).sqrt();
        (radius, TAU * (OUTER - radius) / self.pitch)
    }

    fn point(&self, distance: f64) -> String {
        let (radius, angle) = self.at(distance);
        format!(
            "{:.1} {:.1}",
            500.0 + radius * angle.sin(),
            500.0 - radius * angle.cos()
        )
    }

    /// from から to までの線。長い線は、60° ほどの弧に分けてつなぐ
    fn line(&self, from: f64, to: f64) -> String {
        let turn = self.at(to).1 - self.at(from).1;
        let parts = (turn / (TAU / 6.0)).ceil().max(1.0) as usize;
        let step = (to - from) / parts as f64;
        let mut path = format!("M{}", self.point(from));
        for part in 0..parts {
            let start = from + step * part as f64;
            let (radius, _) = self.at(start + step / 2.0);
            path.push_str(&format!(
                "A{radius:.1} {radius:.1} 0 0 1 {}",
                self.point(start + step)
            ));
        }
        path
    }
}

/// 盤の溝と線。bpms は初めて掛けた順で、1 曲以上
fn disc(bpms: &[Option<f64>]) -> String {
    let mut ordered: Vec<Option<f64>> = bpms.to_vec();
    // 速い順。分からない曲は最後（内側）。同じ BPM は初めて掛けた順
    ordered.sort_by(|a, b| match (a, b) {
        (Some(a), Some(b)) => b.total_cmp(a),
        _ => b.is_some().cmp(&a.is_some()),
    });
    let rest = if ordered[0].is_some() { UNKNOWN } else { PLAIN };
    let count = ordered.len() as f64;
    let groove = Groove {
        pitch: (AREA / count / LENGTH_MIN).sqrt().min(PITCH_MAX),
    };
    let step = groove.length() / count;
    let width = groove.pitch / 2.0;
    let gap = width + (groove.pitch * 0.2).max(3.0);

    // 同じ色の線は 1 つの path にまとめる。並びは速い順なので、同じ色は続いている
    let mut paths: Vec<(String, String)> = Vec::new();
    for (index, bpm) in ordered.iter().enumerate() {
        let color = bpm.map_or_else(|| rest.to_string(), color);
        let start = step * index as f64;
        let line = groove.line(start + gap / 2.0, start + step - gap / 2.0);
        match paths.last_mut() {
            Some((last, path)) if *last == color => path.push_str(&line),
            _ => paths.push((color, line)),
        }
    }
    let lines: String = paths
        .iter()
        .map(|(color, path)| format!(r#"<path stroke="{color}" d="{path}"/>"#))
        .collect();
    format!(
        r#"<path class="gr" stroke-width="{:.1}" d="{}"/><g class="ln" stroke-width="{width:.1}">{lines}</g>"#,
        width + 5.0,
        groove.line(0.0, groove.length())
    )
}

/// 数字の下に敷く、BPM の幅の色の帯
fn gradient(low: i64, high: i64) -> String {
    if low == high {
        return color(low as f64);
    }
    let (from, to) = (low as f64, high as f64);
    let inner = SCALE
        .iter()
        .map(|(bpm, _)| *bpm)
        .filter(|bpm| from < *bpm && *bpm < to);
    let stops: Vec<String> = std::iter::once(from)
        .chain(inner)
        .chain(std::iter::once(to))
        .map(|bpm| {
            let at = (bpm - from) / (to - from) * 100.0;
            format!("{} {at:.1}%", color(bpm))
        })
        .collect();
    format!("linear-gradient(90deg, {})", stops.join(", "))
}

fn stats(page: &Page) -> Vec<(&'static str, String)> {
    let count = |value: usize, unit: &str| format!("{}<small>{unit}</small>", number(value));
    let mut stats = vec![("掛けた曲", count(page.songs.len(), "曲"))];
    if !page.artists.is_empty() {
        stats.push(("アーティスト", count(page.artists.len(), "組")));
    }
    if let Some((low, high)) = page.bpm_range() {
        let label = if page.songs.iter().any(|song| song.bpm.is_none()) {
            "BPM（灰色は不明）"
        } else {
            "BPM"
        };
        let text = if low == high {
            low.to_string()
        } else {
            format!("{low}<i>–</i>{high}")
        };
        stats.push((
            label,
            format!(
                r#"<span class="bpm">{text}<u style="background: {}"></u></span>"#,
                gradient(low, high)
            ),
        ));
    }
    if let Some(djs) = page.djs {
        stats.push(("DJ した回数", count(djs, "回")));
    }
    stats
}

pub(super) fn draw(page: &Page, _: &ImageInput, slots: &mut Slots) -> Option<String> {
    let bpms: Vec<Option<f64>> = page
        .by_first
        .iter()
        .map(|index| page.songs[*index].bpm)
        .collect();
    slots.html("disc", disc(&bpms));
    match page.year {
        Some(year) => slots.html("year", format!(r#"<p class="yr">{year}</p>"#)),
        None => slots.html(
            "year",
            format!(
                r#"<p class="yr d">{}<br>–{}</p>"#,
                page.first.format("%Y/%m/%d"),
                page.last.format("%Y/%m/%d")
            ),
        ),
    }
    slots.text(
        "note",
        if page.bpm_range().is_some() {
            "掛けた曲を、BPM の速い順に外から並べた盤。線 1 本が 1 曲。"
        } else {
            "掛けた曲を並べた盤。線 1 本が 1 曲。"
        },
    );
    let stats = stats(page);
    slots.html(
        "class",
        if stats.len() > 3 { "four" } else { "" }.to_string(),
    );
    slots.html(
        "stats",
        stats
            .iter()
            .map(|(label, value)| format!("<div><dt>{label}</dt><dd>{value}</dd></div>"))
            .collect(),
    );
    slots.html("songs", song_rows(page, SONGS_SHOWN));
    slots.html("artists", spans(page.artists.iter().take(ARTISTS_SHOWN)));
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_bpm_is_always_the_same_color() {
        assert_eq!(color(125.0), "#e2609c");
        assert_eq!(color(124.6), color(125.4));
        // 目盛りの外は端の色
        assert_eq!(color(60.0), "#4657d6");
        assert_eq!(color(200.0), "#ffe08a");
    }

    #[test]
    fn every_song_is_one_line() {
        // M は溝の 1 本と、曲の線
        for count in [1, 2, 29, 600, 5000] {
            let bpms: Vec<Option<f64>> =
                (0..count).map(|i| Some(90.0 + f64::from(i % 80))).collect();
            let svg = disc(&bpms);
            assert_eq!(svg.matches('M').count(), count as usize + 1);
            assert!(!svg.contains("NaN") && !svg.contains("inf"), "{count}");
        }
    }

    #[test]
    fn songs_without_bpm_come_last_in_grey() {
        let svg = disc(&[None, Some(128.0), Some(174.0)]);
        let order: Vec<usize> = ["#ffe08a", &color(128.0), UNKNOWN]
            .iter()
            .map(|c| svg.find(c.to_owned()).unwrap())
            .collect();
        assert!(order.is_sorted(), "{order:?}");
        assert!(disc(&[None, None]).contains(PLAIN));
    }

    #[test]
    fn the_groove_ends_at_the_inner_radius() {
        let groove = Groove { pitch: 12.0 };
        assert!((groove.at(0.0).0 - OUTER).abs() < 1e-6);
        assert!((groove.at(groove.length()).0 - INNER).abs() < 1e-6);
    }
}
