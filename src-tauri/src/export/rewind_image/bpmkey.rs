//! 図案「BPM とキー」：縦が BPM（上が遅い）、横がキー（1〜12）のマスに、掛けた曲の数を色で置く。

use super::{number, song_rows, spans, ImageInput, Page, Slots};

const ROWS: usize = 9;
const KEYS: usize = 12;
/// 図の幅と、左の目盛りの幅
const WIDTH: f64 = 960.0;
const AXIS: f64 = 84.0;
const GAP: f64 = 8.0;
/// マスの色。0 は曲なし、5 がいちばん多い
const COLORS: [&str; 6] = [
    "#561a37", "#8f2b46", "#c9433f", "#ee7038", "#fba945", "#ffe6a6",
];
/// 色の区切り（この数以上で次の段）。いちばん上の段に、曲のあるマスの 8% 以上が入るものを、大きいほうから選ぶ
const CUTS: [&[usize]; 8] = [
    &[1, 4, 12, 36, 100],
    &[1, 3, 8, 20, 50],
    &[1, 2, 4, 8, 16],
    &[1, 2, 3, 5, 8],
    &[1, 2, 3, 5],
    &[1, 2, 3],
    &[1, 2],
    &[1],
];
/// これより少ないと、まばらに見える
const ENOUGH: usize = 60;

/// 縦の目盛り。いちばん上の行の始まりと、1 行の幅
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Scale {
    base: i64,
    step: i64,
}

impl Scale {
    /// ふつうは 8 BPM ずつの同じ目盛り（〜111、112、…、168〜）。曲の 9 割が狭い範囲に集まるなら、刻みを
    /// 細かくして真ん中に寄せる。端の行に曲の 4 分の 1 より多くが固まるなら、両端の行に集まる曲が
    /// いちばん少なくなる所まで、目盛りごとずらす
    fn new(bpms: &[f64]) -> Self {
        let mut sorted = bpms.to_vec();
        sorted.sort_by(f64::total_cmp);
        let at = |rate: f64| {
            let index = (sorted.len().saturating_sub(1) as f64 * rate).round() as usize;
            sorted.get(index).copied().unwrap_or(0.0)
        };
        let (low, high) = (at(0.05), at(0.95));
        let share = |count: usize| count as f64 / sorted.len().max(1) as f64;
        let step = [1, 2, 4]
            .into_iter()
            .find(|step| high - low < 7.0 * f64::from(*step))
            .map_or(8, i64::from);
        let rows = ROWS as i64;
        if sorted.is_empty() {
            return Scale { base: 104, step: 8 };
        }
        if step < 8 {
            let base = ((low + high) / 2.0 / step as f64 - rows as f64 / 2.0).round() as i64 * step;
            return Scale { base, step };
        }
        let farthest = if share(sorted.iter().filter(|bpm| **bpm < 112.0).count()) > 0.25 {
            ((low / 8.0).floor() as i64 * 8).min(104)
        } else if share(sorted.iter().filter(|bpm| **bpm >= 168.0).count()) > 0.25 {
            ((high / 8.0).floor() as i64 * 8 - 64).max(104)
        } else {
            104
        };
        // 片方の端に合わせて動かしすぎると、反対の端に固まる。同じ数なら、ふつうの目盛りに近いほう
        let crowded = |scale: &Scale| {
            let edge = |row: usize| sorted.iter().filter(|bpm| scale.row(**bpm) == row).count();
            edge(0).max(edge(ROWS - 1))
        };
        (0..=(farthest - 104).abs() / 8)
            .map(|moved| Scale {
                base: 104 + (farthest - 104).signum() * moved * 8,
                step,
            })
            .min_by_key(crowded)
            .unwrap_or(Scale { base: 104, step })
    }

    /// 上の行ほど遅い。外れた曲は端の行に入れる
    fn row(&self, bpm: f64) -> usize {
        let row = ((bpm - self.base as f64) / self.step as f64).floor();
        row.clamp(0.0, (ROWS - 1) as f64) as usize
    }
}

fn grid(points: &[(f64, u8)], scale: Scale) -> [[usize; KEYS]; ROWS] {
    let mut cells = [[0; KEYS]; ROWS];
    for (bpm, key) in points {
        cells[scale.row(*bpm)][usize::from(*key) - 1] += 1;
    }
    cells
}

/// 色の段
struct Levels {
    cuts: &'static [usize],
    /// 区切りごとの色の番号。区切りが少なくても、いちばん上は同じ明るさにする
    ramp: &'static [usize],
}

impl Levels {
    fn new(cells: &[[usize; KEYS]; ROWS]) -> Self {
        let used: Vec<usize> = cells.iter().flatten().copied().filter(|c| *c > 0).collect();
        let cuts = CUTS
            .into_iter()
            .find(|cuts| {
                let top = cuts.last().copied().unwrap_or(1);
                let bright = used.iter().filter(|count| **count >= top).count();
                bright as f64 >= used.len() as f64 * 0.08 && bright > 0
            })
            .unwrap_or(CUTS[CUTS.len() - 1]);
        let ramp: &[usize] = match cuts.len() {
            5 => &[1, 2, 3, 4, 5],
            4 => &[2, 3, 4, 5],
            3 => &[2, 3, 5],
            2 => &[3, 5],
            _ => &[5],
        };
        Levels { cuts, ramp }
    }

    fn color(&self, count: usize) -> &'static str {
        let passed = self.cuts.iter().filter(|cut| count >= **cut).count();
        match passed.checked_sub(1) {
            Some(index) => COLORS[self.ramp[index]],
            None => COLORS[0],
        }
    }
}

fn chart(cells: &[[usize; KEYS]; ROWS], levels: &Levels, scale: Scale) -> String {
    let pitch = (WIDTH - AXIS) / KEYS as f64;
    let bottom = pitch * ROWS as f64;
    let side = pitch - GAP;
    let edge = AXIS - 14.0;
    let mut svg = String::new();
    for (row, counts) in cells.iter().enumerate() {
        let y = row as f64 * pitch;
        for (key, count) in counts.iter().enumerate() {
            svg.push_str(&format!(
                r#"<rect x="{:.1}" y="{:.1}" width="{side:.1}" height="{side:.1}" rx="9" fill="{}"/>"#,
                AXIS + key as f64 * pitch + GAP / 2.0,
                y + GAP / 2.0,
                levels.color(*count)
            ));
        }
        // 行の境目に、その BPM を書く
        if row > 0 {
            svg.push_str(&format!(
                r#"<text x="{edge}" y="{:.1}" text-anchor="end">{}</text>"#,
                y + 10.0,
                scale.base + row as i64 * scale.step
            ));
        }
    }
    for key in 1..=KEYS {
        svg.push_str(&format!(
            r#"<text x="{:.1}" y="{:.1}" text-anchor="middle">{key}</text>"#,
            AXIS + (key as f64 - 0.5) * pitch,
            bottom + 38.0
        ));
    }
    let height = (bottom + 50.0).ceil();
    format!(
        r#"<svg width="{WIDTH}" height="{height}">{svg}<text x="{edge}" y="30" text-anchor="end" class="ax">BPM</text><text x="{edge}" y="{:.1}" text-anchor="end" class="ax">キー</text></svg>"#,
        bottom + 38.0
    )
}

pub(super) fn draw(page: &Page, _: &ImageInput, slots: &mut Slots) -> Option<String> {
    let points: Vec<(f64, u8)> = page
        .songs
        .iter()
        .filter_map(|song| Some((song.bpm?, song.key?)))
        .collect();
    let bpms: Vec<f64> = points.iter().map(|(bpm, _)| *bpm).collect();
    let scale = Scale::new(&bpms);
    let cells = grid(&points, scale);
    let levels = Levels::new(&cells);
    slots.html("chart", chart(&cells, &levels, scale));
    slots.html(
        "legend",
        levels
            .ramp
            .iter()
            .map(|level| format!(r#"<i style="background: {}"></i>"#, COLORS[*level]))
            .collect(),
    );
    let total = page.songs.len();
    let partial = points.len() < total;
    slots.html(
        "missing",
        if partial {
            format!("。両方が分かる {} 曲で描いた", number(points.len()))
        } else {
            String::new()
        },
    );
    slots.html(
        "title",
        match page.year {
            Some(year) => format!("Rewind {year}"),
            None => format!("Rewind<i>{}</i>", page.dates()),
        },
    );

    let mut stats = vec![
        format!("<span><b>{}</b>曲</span>", number(total)),
        format!("<span><b>{}</b>組</span>", number(page.artists.len())),
    ];
    if let Some(djs) = page.djs {
        // 曲や組と並べると何の回数か分からないので、DJ を付ける
        stats.push(format!(
            "<span>DJ<b class=\"dj-count\">{}</b>回</span>",
            number(djs)
        ));
    }
    slots.html(
        "class",
        if stats.len() > 2 { "wide" } else { "" }.to_string(),
    );
    // 桁が多い人は数字を小さくして 1 行に収める
    let digits = format!("{total}{}", page.artists.len()).len();
    let size = match digits {
        _ if stats.len() > 2 => 92,
        ..=5 => 104,
        6..=7 => 74,
        _ => 64,
    };
    slots.html("stat_size", size.to_string());
    slots.html("stats", stats.concat());
    slots.html("songs", song_rows(page, 5));
    slots.html("artists", spans(page.artists.iter().take(5)));
    (points.len() < ENOUGH || points.len() * 2 < total).then(|| {
        format!(
            "BPM とキーの両方が分かるのは、{} 曲のうち {} 曲です。",
            number(total),
            number(points.len())
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spread(from: i32, to: i32) -> Vec<f64> {
        (from..=to).map(f64::from).collect()
    }

    #[test]
    fn the_usual_scale_is_the_same_for_everyone() {
        let usual = Scale { base: 104, step: 8 };
        assert_eq!(Scale::new(&spread(100, 178)), usual);
        assert_eq!(Scale::new(&[]), usual);
    }

    #[test]
    fn a_narrow_or_shifted_collection_moves_the_scale() {
        // 122〜130 に集まる人は 2 刻み。真ん中の 126 が真ん中の行に入る
        let narrow = Scale::new(&spread(122, 130));
        assert_eq!(narrow.step, 2);
        assert_eq!(narrow.row(126.0), ROWS / 2);
        // 遅い曲、速い曲の多い人は、目盛りごとずれる
        assert!(Scale::new(&spread(70, 130)).base < 104);
        assert!(Scale::new(&spread(150, 220)).base > 104);
    }

    #[test]
    fn moving_the_scale_does_not_crowd_the_other_end() {
        let songs = |groups: &[(i32, i32, usize)]| -> Vec<f64> {
            groups
                .iter()
                .flat_map(|(from, to, count)| {
                    let width = (to - from + 1) as usize;
                    (0..*count).map(move |i| f64::from(*from) + (i % width) as f64)
                })
                .collect()
        };
        // 速い曲が 3 割、残りは 120〜128
        let fast = songs(&[(176, 200, 30), (120, 128, 70)]);
        // 遅い曲も少しあるが、多くは 128〜150
        let slow = songs(&[(64, 68, 8), (85, 110, 18), (128, 150, 74)]);
        for bpms in [fast, slow] {
            let scale = Scale::new(&bpms);
            for row in [0, ROWS - 1] {
                let edge = bpms.iter().filter(|bpm| scale.row(**bpm) == row).count();
                assert!(
                    edge * 3 <= bpms.len(),
                    "{scale:?} の {row} 行目に {edge} 曲"
                );
            }
        }
    }

    #[test]
    fn slower_songs_are_higher() {
        let scale = Scale { base: 104, step: 8 };
        assert_eq!(scale.row(60.0), 0);
        assert_eq!(scale.row(111.9), 0);
        assert_eq!(scale.row(112.0), 1);
        assert_eq!(scale.row(168.0), ROWS - 1);
        assert_eq!(scale.row(300.0), ROWS - 1);
        // 境目の数字も上から増える
        let cells = grid(&[], scale);
        let svg = chart(&cells, &Levels::new(&cells), scale);
        let places: Vec<usize> = [112, 120, 168]
            .iter()
            .map(|bpm| svg.find(&format!(">{bpm}<")).unwrap())
            .collect();
        assert!(places.is_sorted());
        assert_eq!(svg.matches("<rect").count(), ROWS * KEYS);
    }

    #[test]
    fn the_most_songs_are_always_the_brightest() {
        for most in [1usize, 2, 3, 5, 9, 40, 500] {
            let mut cells = [[0; KEYS]; ROWS];
            cells[4][7] = most;
            cells[4][8] = 1;
            let levels = Levels::new(&cells);
            assert_eq!(levels.color(most), COLORS[5], "{most}");
            assert_eq!(levels.color(0), COLORS[0]);
        }
    }
}
