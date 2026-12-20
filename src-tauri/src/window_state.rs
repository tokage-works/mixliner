//! ウィンドウの位置と大きさを覚える（userData/window.json）。
//!
//! 値は物理ピクセルで、最大化していないときの位置と大きさと、最大化していたかを持つ。
//! 設定（settings.json）とは別のファイルにする。壊れていたら捨てて、既定の位置で開く。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOWMAXIMIZED,
    SW_SHOWMINIMIZED, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
};

use crate::json_file::{read_json, write_file_atomic};
use crate::logs;
use crate::sync::lock;

/// userData の中のファイル名
pub const WINDOW_FILE: &str = "window.json";

/// これより小さい値は壊れたものとして使わない
const MIN_WIDTH: i32 = 200;
const MIN_HEIGHT: i32 = 100;
/// タイトルバーのうち、この大きさが見えていれば、マウスでつかめる
const STRIP_HEIGHT: i32 = 32;
const STRIP_MIN_WIDTH: i32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    fn right(&self) -> i32 {
        self.x.saturating_add(self.width)
    }

    fn bottom(&self) -> i32 {
        self.y.saturating_add(self.height)
    }

    fn overlap(&self, other: &Rect) -> (i32, i32) {
        let width = self.right().min(other.right()) - self.x.max(other.x);
        let height = self.bottom().min(other.bottom()) - self.y.max(other.y);
        (width.max(0), height.max(0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

/// モニターの作業領域（タスクバーを除いた範囲）
#[derive(Debug, Clone, Default)]
pub struct Screens {
    pub work_areas: Vec<Rect>,
    /// 主モニターの作業領域の、モニターの左上からのずれ（タスクバーが上か左にあるとき）
    pub work_offset: (i32, i32),
}

/// ウィンドウの位置を、つかめる所に直す。タイトルバーがどこかの作業領域に見えていればそのまま使い、
/// 見えなければ（モニターを外した、解像度を変えた）、いちばん重なる作業領域に収める。
pub fn fit(rect: Rect, work_areas: &[Rect]) -> Rect {
    let strip = Rect {
        height: STRIP_HEIGHT,
        ..rect
    };
    let reachable = work_areas.iter().any(|area| {
        let (width, height) = strip.overlap(area);
        width >= STRIP_MIN_WIDTH && height >= STRIP_HEIGHT
    });
    if reachable {
        return rect;
    }
    let area_of = |area: &Rect| {
        let (width, height) = rect.overlap(area);
        i64::from(width) * i64::from(height)
    };
    // 同じ広さ（どこにも重ならないときなど）なら、先にあるもの（主モニター）を選ぶ
    let Some(best) = work_areas.iter().rev().max_by_key(|area| area_of(area)) else {
        return rect;
    };
    let width = rect.width.min(best.width);
    let height = rect.height.min(best.height);
    Rect {
        x: rect.x.clamp(best.x, best.right() - width),
        y: rect.y.clamp(best.y, best.bottom() - height),
        width,
        height,
    }
}

/// 初めて開くウィンドウの位置と大きさ（枠を含む）。作業領域に収まるまで縮め（最小の大きさより小さくはしない）、
/// anchor（メインは作業領域、子ウィンドウはメインのウィンドウ）の真ん中に置いて、作業領域からはみ出さないよう寄せる。
/// 既定の大きさが、拡大率 150% の 1080p（作業領域 約 1280×672）に入らないため。
pub fn initial(size: (i32, i32), min_size: (i32, i32), anchor: Rect, work: Rect) -> Rect {
    let width = size.0.min(work.width).max(min_size.0);
    let height = size.1.min(work.height).max(min_size.1);
    let x = anchor.x + (anchor.width - width) / 2;
    let y = anchor.y + (anchor.height - height) / 2;
    Rect {
        // 作業領域より大きいとき（最小の大きさが入らない）は左上をそろえる
        x: x.min(work.right() - width).max(work.x),
        y: y.min(work.bottom() - height).max(work.y),
        width,
        height,
    }
}

/// GetWindowPlacement の値から作る。normal は作業領域が原点の座標なので、画面の座標に直す。
fn from_win32(show: u32, flags: u32, normal: RECT, work_offset: (i32, i32)) -> Placement {
    let maximized = show == SW_SHOWMAXIMIZED.0 as u32
        || (show == SW_SHOWMINIMIZED.0 as u32 && flags & WPF_RESTORETOMAXIMIZED.0 != 0);
    Placement {
        x: normal.left + work_offset.0,
        y: normal.top + work_offset.1,
        width: normal.right - normal.left,
        height: normal.bottom - normal.top,
        maximized,
    }
}

/// 今のウィンドウの、最大化していないときの位置と大きさ。
pub fn capture(hwnd: HWND, screens: &Screens) -> Option<Placement> {
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: placement は length を入れた自前の変数で、呼び出しの間だけ書き込まれる。hwnd が無効なら失敗が返る
    unsafe { GetWindowPlacement(hwnd, &mut placement) }.ok()?;
    Some(from_win32(
        placement.showCmd,
        placement.flags.0,
        placement.rcNormalPosition,
        screens.work_offset,
    ))
}

/// 隠したままのウィンドウを、覚えた位置へ動かす。
pub fn apply(hwnd: HWND, placement: &Placement, screens: &Screens) {
    let rect = fit(
        Rect {
            x: placement.x,
            y: placement.y,
            width: placement.width,
            height: placement.height,
        },
        &screens.work_areas,
    );
    move_to(hwnd, rect);
}

/// 隠したままのウィンドウを、その位置と大きさ（枠を含む物理ピクセル）にする。
pub fn move_to(hwnd: HWND, rect: Rect) {
    // 1 回目で拡大率の違うモニターへ移ると大きさが変わるので、2 回目で正しい大きさにする
    for _ in 0..2 {
        // SAFETY: ポインターは渡さない。hwnd が無効なら失敗が返るだけ
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                None,
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }
}

/// ウィンドウごとに覚えた位置と大きさ。
pub struct WindowStates {
    path: PathBuf,
    states: Mutex<BTreeMap<String, Placement>>,
    /// ファイルに書く順番を守る。取る順番は write、states の順
    write: Mutex<()>,
}

impl WindowStates {
    /// 保存したものを読む。無い、壊れている、小さすぎるものは無かったことにする。
    pub fn load(path: PathBuf) -> Self {
        let mut states = BTreeMap::new();
        if let Some(serde_json::Value::Object(saved)) = read_json(&path) {
            for (label, value) in saved {
                if let Ok(placement) = serde_json::from_value::<Placement>(value) {
                    if placement.width >= MIN_WIDTH && placement.height >= MIN_HEIGHT {
                        states.insert(label, placement);
                    }
                }
            }
        }
        Self {
            path,
            states: Mutex::new(states),
            write: Mutex::new(()),
        }
    }

    pub fn get(&self, label: &str) -> Option<Placement> {
        lock(&self.states).get(label).copied()
    }

    /// 覚える。前と違えば true（まだ書かない）。
    pub fn set(&self, label: &str, placement: Placement) -> bool {
        lock(&self.states).insert(label.to_string(), placement) != Some(placement)
    }

    /// 覚えているものをすべて書く。失敗しても位置を忘れるだけなので、ログにだけ残す。
    pub fn save(&self) {
        let _writing = lock(&self.write);
        let states = lock(&self.states).clone();
        let written = serde_json::to_vec_pretty(&states)
            .map_err(std::io::Error::other)
            .and_then(|data| write_file_atomic(&self.path, data));
        if written.is_err() {
            logs::failure("window_state.save", Some("OSError"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: Rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1040,
    };
    const RIGHT: Rect = Rect {
        x: 1920,
        y: 0,
        width: 2560,
        height: 1400,
    };

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn reachable_windows_are_not_moved() {
        // 2 枚目のモニター、少しはみ出したもの、2 枚にまたがるもの
        for r in [
            rect(2000, 100, 1180, 700),
            rect(-8, 0, 1180, 700),
            rect(1800, 900, 1180, 700),
        ] {
            assert_eq!(fit(r, &[MAIN, RIGHT]), r);
        }
    }

    #[test]
    fn windows_on_a_removed_monitor_come_back() {
        // 右のモニターを外した
        assert_eq!(
            fit(rect(2000, 100, 1180, 700), &[MAIN]),
            rect(740, 100, 1180, 700)
        );
        // タイトルバーが上へはみ出している
        assert_eq!(
            fit(rect(100, -300, 1180, 700), &[MAIN]),
            rect(100, 0, 1180, 700)
        );
        // 画面より大きければ縮める
        assert_eq!(
            fit(rect(5000, 5000, 3000, 2000), &[MAIN]),
            rect(0, 0, 1920, 1040)
        );
        // どこにも重ならなければ主モニター（先頭）
        assert_eq!(
            fit(rect(-9000, 0, 800, 600), &[MAIN, RIGHT]),
            rect(0, 0, 800, 600)
        );
        // モニターが分からなければ、そのまま
        let r = rect(5000, 0, 800, 600);
        assert_eq!(fit(r, &[]), r);
    }

    #[test]
    fn first_windows_fit_the_work_area() {
        // 1080p を 150% で使う画面の作業領域（物理ピクセル）。既定の 1180×700 は枠を含めて 1770×1110
        let laptop = rect(0, 0, 1920, 1008);
        assert_eq!(
            initial((1770, 1110), (1230, 840), laptop, laptop),
            rect(75, 0, 1770, 1008)
        );
        // 入る画面では大きさを変えず、真ん中に置く
        assert_eq!(
            initial((1196, 739), (836, 559), MAIN, MAIN),
            rect(362, 150, 1196, 739)
        );
        // 2 枚目のモニター（作業領域の原点がずれている）
        assert_eq!(
            initial((1196, 739), (836, 559), RIGHT, RIGHT),
            rect(1920 + 682, 330, 1196, 739)
        );
        // 最小の大きさより小さくはしない。入らなければ左上をそろえる
        assert_eq!(
            initial(
                (1196, 739),
                (836, 559),
                rect(0, 0, 800, 500),
                rect(0, 0, 800, 500)
            ),
            rect(0, 0, 836, 559)
        );
    }

    #[test]
    fn child_windows_open_over_the_main_window() {
        // メインの真ん中
        let main = rect(100, 100, 1196, 739);
        assert_eq!(
            initial((1116, 739), (656, 519), main, MAIN),
            rect(140, 100, 1116, 739)
        );
        // メインが端にあれば、作業領域からはみ出さないよう寄せる
        let main = rect(1500, 600, 1196, 739);
        assert_eq!(
            initial((1116, 739), (656, 519), main, MAIN),
            rect(804, 301, 1116, 739)
        );
    }

    #[test]
    fn placement_keeps_normal_size_while_maximized_or_minimized() {
        let normal = RECT {
            left: 10,
            top: 20,
            right: 1190,
            bottom: 720,
        };
        let shown = from_win32(1, 0, normal, (0, 40));
        assert_eq!(
            shown,
            Placement {
                x: 10,
                y: 60,
                width: 1180,
                height: 700,
                maximized: false
            }
        );
        assert!(from_win32(3, 0, normal, (0, 0)).maximized);
        // 最大化から最小化したものは、最大化で戻る
        assert!(from_win32(2, WPF_RESTORETOMAXIMIZED.0, normal, (0, 0)).maximized);
        assert!(!from_win32(2, 0, normal, (0, 0)).maximized);
    }

    #[test]
    fn states_survive_a_restart_and_broken_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(WINDOW_FILE);
        let states = WindowStates::load(path.clone());
        assert_eq!(states.get("main"), None);
        let placement = Placement {
            x: -5,
            y: 7,
            width: 1200,
            height: 800,
            maximized: true,
        };
        assert!(states.set("main", placement));
        assert!(!states.set("main", placement));
        states.save();
        assert_eq!(
            WindowStates::load(path.clone()).get("main"),
            Some(placement)
        );
        // 片方だけ壊れていても、もう片方は使う
        std::fs::write(
            &path,
            r#"{"main":{"x":1,"y":2,"width":5,"height":5,"maximized":false},"other":3,"preview":{"x":1,"y":2,"width":900,"height":600,"maximized":false}}"#,
        )
        .unwrap();
        let states = WindowStates::load(path.clone());
        assert_eq!(states.get("main"), None);
        assert!(states.get("preview").is_some());
        std::fs::write(&path, "{").unwrap();
        assert_eq!(WindowStates::load(path).get("preview"), None);
    }
}
