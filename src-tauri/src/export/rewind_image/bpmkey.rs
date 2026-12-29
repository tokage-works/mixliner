//! 図案「BPM とキー」：縦が BPM（上が遅い）、横がキー（1〜12）。曲数を丸の色と大きさで示す。

const ROWS: usize = 9;
const KEYS: usize = 12;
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

/// 丸と凡例で同じ区切りを使う。区切りは各段に入る最小曲数。
fn cuts(cells: &[[usize; KEYS]; ROWS]) -> &'static [usize] {
    let used: Vec<usize> = cells.iter().flatten().copied().filter(|c| *c > 0).collect();
    let cuts = CUTS
        .into_iter()
        .find(|cuts| {
            let top = cuts.last().copied().unwrap_or(1);
            let bright = used.iter().filter(|count| **count >= top).count();
            bright as f64 >= used.len() as f64 * 0.08 && bright > 0
        })
        .unwrap_or(CUTS[CUTS.len() - 1]);
    // 2 曲以上のマスが 8% に届かないときでも、1 曲と 2 曲以上は区別する。
    if cuts.len() == 1 && used.iter().any(|&n| n >= 2) {
        return &[1, 2];
    }
    cuts
}

pub(super) struct Chart {
    pub axes: Vec<String>,
    pub matrix: [[usize; KEYS]; ROWS],
    pub cuts: &'static [usize],
}

pub(super) fn chart(points: &[(f64, u8)]) -> Chart {
    let bpms: Vec<f64> = points.iter().map(|(bpm, _)| *bpm).collect();
    let scale = Scale::new(&bpms);
    let matrix = grid(points, scale);
    let axes = (0..ROWS)
        .map(|row| {
            if row == 0 {
                format!("<{}", scale.base + scale.step)
            } else {
                format!("{}~", scale.base + row as i64 * scale.step)
            }
        })
        .collect();
    Chart {
        axes,
        cuts: cuts(&matrix),
        matrix,
    }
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
        // 各段の下限も上から増える。先頭だけ上限未満。
        let bpm = chart(&[]);
        assert_eq!(
            bpm.axes,
            ["<112", "112~", "120~", "128~", "136~", "144~", "152~", "160~", "168~"]
        );
        assert_eq!(bpm.matrix, [[0; KEYS]; ROWS]);
    }

    #[test]
    fn a_rare_pair_stands_out_from_single_songs() {
        // 2 曲のマスは 16 個のうち 1 個だけ（8% 未満）
        let mut cells = [[0; KEYS]; ROWS];
        cells[0].fill(1);
        cells[1][..4].fill(1);
        cells[1][3] = 2;
        assert_eq!(cuts(&cells), &[1, 2]);
    }

    #[test]
    fn legend_covers_all_counts_and_ignores_empty_cells() {
        for (n, expected) in [
            (0, 1),
            (1, 1),
            (2, 2),
            (3, 3),
            (5, 5),
            (8, 8),
            (16, 16),
            (50, 50),
            (100, 100),
            (900, 100),
        ] {
            let mut cells = [[0; KEYS]; ROWS];
            cells[0][0] = n;
            assert_eq!(cuts(&cells).last(), Some(&expected));
        }
    }

    #[test]
    fn chart_counts_every_known_song_once() {
        let chart = chart(&[(128., 1), (129., 12), (128., 1)]);
        assert_eq!(chart.matrix.iter().flatten().sum::<usize>(), 3);
        assert_eq!(chart.matrix.iter().map(|row| row[0]).sum::<usize>(), 2);
        assert_eq!(chart.matrix.iter().map(|row| row[11]).sum::<usize>(), 1);
    }
}
