//! セトリ画像を撮る間、セトリ編集・画像化のウィンドウの上に、直前の見た目の静止画を重ねる。
//!
//! 撮影（capture.rs）は、WebView2 の表示の範囲を一時的に撮る範囲へ切り替える。その間
//! ウィンドウの中身がセトリの部分だけに一瞬変わって見える。画面の側でも、撮る前に上のバーと
//! スクロールの位置を動かす。これらを見せないため、動かす前の画面を写した窓を、ウィンドウの
//! 表示域にぴったり重ねる。重ねる窓はクリックを素通しし、フォーカスを取らない。
//!
//! 窓は作ったスレッドでしか消せないので、作るのも消すのも UI スレッドで行う。

use std::cell::Cell;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    GetDC, ReleaseDC, SelectObject, AC_SRC_OVER, BLENDFUNCTION, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetClientRect, ShowWindow, UpdateLayeredWindow,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_POPUP,
};

thread_local! {
    /// 今重ねている窓（UI スレッドだけが触る）
    static CURRENT: Cell<Option<HWND>> = const { Cell::new(None) };
}

/// owner の表示域に、今の見た目の静止画を重ねる。重ねていた窓があれば先に外す。UI スレッドで呼ぶ。
/// 重ねられなかった（最小化している、窓を作れないなど）ときは何もしない。
pub fn show(owner: HWND) {
    clear();
    let overlay = unsafe { create(owner) };
    CURRENT.with(|current| current.set(overlay));
}

/// 重ねている窓を外す。UI スレッドで呼ぶ。
pub fn clear() {
    if let Some(overlay) = CURRENT.with(Cell::take) {
        unsafe {
            let _ = DestroyWindow(overlay);
        }
    }
}

unsafe fn create(owner: HWND) -> Option<HWND> {
    let mut rect = Default::default();
    GetClientRect(owner, &mut rect).ok()?;
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    if width <= 0 || height <= 0 {
        return None;
    }
    let mut origin = POINT { x: 0, y: 0 };
    if !ClientToScreen(owner, &mut origin).as_bool() {
        return None;
    }

    // 画面に出ている見た目（WebView2 の描画を含む）を写す
    let screen = GetDC(None);
    if screen.is_invalid() {
        return None;
    }
    let memory = CreateCompatibleDC(Some(screen));
    let bitmap = CreateCompatibleBitmap(screen, width, height);
    let previous = SelectObject(memory, bitmap.into());
    let copied = BitBlt(
        memory,
        0,
        0,
        width,
        height,
        Some(screen),
        origin.x,
        origin.y,
        SRCCOPY,
    )
    .is_ok();

    let overlay = if copied {
        // 定義済みの STATIC を使う（描画は UpdateLayeredWindow の絵だけで、窓の処理は要らない）
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            PCWSTR::null(),
            WS_POPUP,
            origin.x,
            origin.y,
            width,
            height,
            Some(owner),
            None,
            None,
            None,
        )
        .ok()
    } else {
        None
    };
    let overlay = overlay.filter(|&overlay| {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            // 写した絵の透明度は使わず、不透明で重ねる
            SourceConstantAlpha: 255,
            AlphaFormat: 0,
        };
        let drawn = UpdateLayeredWindow(
            overlay,
            Some(screen),
            Some(&origin),
            Some(&SIZE {
                cx: width,
                cy: height,
            }),
            Some(memory),
            Some(&POINT { x: 0, y: 0 }),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
        .is_ok();
        if !drawn {
            let _ = DestroyWindow(overlay);
        }
        drawn
    });

    // 窓は写した絵を自分で持つので、ここで片付ける
    SelectObject(memory, previous);
    let _ = DeleteObject(bitmap.into());
    let _ = DeleteDC(memory);
    ReleaseDC(None, screen);

    let overlay = overlay?;
    let _ = ShowWindow(overlay, SW_SHOWNOACTIVATE);
    // 重ねた窓が画面に出るまで待つ（この後で画面の側が見た目を動かすため）
    let _ = DwmFlush();
    Some(overlay)
}
