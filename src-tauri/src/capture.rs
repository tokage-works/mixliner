//! ウィンドウの一部を PNG にする。
//!
//! 撮影は WebView2 の CallDevToolsProtocolMethod で Page.captureScreenshot を呼ぶ。
//! captureBeyondViewport を付けると、ウィンドウの外（スクロールの先）まで 1 枚に撮れる。
//! DevTools の画面を無効にした本番の設定でも使える。
//!
//! WebView2 は UI スレッドでしか触れないので、呼び出しは with_webview で UI スレッドへ渡し、
//! 結果はこのスレッドで待つ。UI スレッドから呼ぶと固まるので、画面から呼ばれた関数
//! （別スレッドで動くコマンド）からだけ使う。

use std::sync::mpsc;
use std::time::Duration;

use base64::Engine;
use tauri::WebviewWindow;
use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
use windows::core::HSTRING;

const CAPTURE_TIMEOUT: Duration = Duration::from_secs(30);
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// 撮る範囲（ページ座標）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clip {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 撮る大きさ。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    /// 出来上がりの倍率（clip の幅 × これが PNG の幅）
    pub output: f64,
    /// ウィンドウの表示の拡大率。WebView2 は撮った画像の大きさにこれを掛ける
    pub pixel_ratio: f64,
}

/// 撮影できなかった理由。中身は画面へ出さず、ログに種類だけを書く。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureError {
    Timeout,
    Failed,
    BadResult,
    NotPng,
}

impl CaptureError {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Failed => "failed",
            Self::BadResult => "bad_result",
            Self::NotPng => "not_png",
        }
    }
}

/// PNG の IHDR から幅を読む。読めなければ 0。
pub fn png_width(png: &[u8]) -> u32 {
    match png.get(16..20) {
        Some(bytes) => u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        None => 0,
    }
}

/// CDP に渡す引数。
fn capture_params(clip: Clip, scale: f64) -> String {
    serde_json::json!({
        "format": "png",
        "clip": {
            "x": clip.x,
            "y": clip.y,
            "width": clip.width,
            "height": clip.height,
            "scale": scale,
        },
        "captureBeyondViewport": true,
    })
    .to_string()
}

/// CDP の結果（{"data": "<base64>"}）から PNG を取り出す。
fn decode_result(json: &str) -> Result<Vec<u8>, CaptureError> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|_| CaptureError::BadResult)?;
    let data = value
        .get("data")
        .and_then(|v| v.as_str())
        .ok_or(CaptureError::BadResult)?;
    let png = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| CaptureError::BadResult)?;
    if !png.starts_with(PNG_SIGNATURE) {
        return Err(CaptureError::NotPng);
    }
    Ok(png)
}

/// 幅が期待と違うときの、撮り直しの倍率。撮り直しが要らなければ None。asked は 1 回目に頼んだ倍率。
fn corrected_scale(clip_width: f64, output: f64, asked: f64, actual_width: u32) -> Option<f64> {
    let expected = (clip_width * output).round();
    let actual = f64::from(actual_width);
    if actual > 0.0 && (actual - expected).abs() > 1.0 {
        Some(asked * expected / actual)
    } else {
        None
    }
}

/// ページ座標の clip の範囲を、幅が clip の幅 × scale の PNG にする。
///
/// 結果の大きさには Windows の表示の拡大率（125 % など）が掛かるので、その分を割って頼む。
/// それでも幅が違えば（拡大率が違っていた）、倍率を補正して撮り直す。
pub fn capture_png(
    window: &WebviewWindow,
    clip: Clip,
    scale: Scale,
) -> Result<Vec<u8>, CaptureError> {
    let asked = scale.output / scale.pixel_ratio;
    let png = capture_once(window, clip, asked)?;
    match corrected_scale(clip.width, scale.output, asked, png_width(&png)) {
        Some(retry_scale) => capture_once(window, clip, retry_scale),
        None => Ok(png),
    }
}

fn capture_once(window: &WebviewWindow, clip: Clip, scale: f64) -> Result<Vec<u8>, CaptureError> {
    let params = capture_params(clip, scale);
    let (sender, receiver) = mpsc::channel::<Result<String, ()>>();
    let on_ui = sender.clone();
    window
        .with_webview(move |webview| {
            let on_done = on_ui.clone();
            let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                move |result, json| {
                    let _ = on_done.send(result.map(|()| json).map_err(|_| ()));
                    Ok(())
                },
            ));
            let started = unsafe {
                webview.controller().CoreWebView2().and_then(|core| {
                    core.CallDevToolsProtocolMethod(
                        &HSTRING::from("Page.captureScreenshot"),
                        &HSTRING::from(params),
                        &handler,
                    )
                })
            };
            if started.is_err() {
                let _ = on_ui.send(Err(()));
            }
        })
        .map_err(|_| CaptureError::Failed)?;
    drop(sender);
    match receiver.recv_timeout(CAPTURE_TIMEOUT) {
        Ok(Ok(json)) => decode_result(&json),
        Ok(Err(())) => Err(CaptureError::Failed),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(CaptureError::Timeout),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(CaptureError::Failed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_width_reads_ihdr() {
        let mut png = PNG_SIGNATURE.to_vec();
        png.extend_from_slice(&[0, 0, 0, 13]);
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&2160u32.to_be_bytes());
        png.extend_from_slice(&12000u32.to_be_bytes());
        assert_eq!(png_width(&png), 2160);
        assert_eq!(png_width(b"short"), 0);
    }

    #[test]
    fn params_carry_clip_and_scale() {
        let params = capture_params(
            Clip {
                x: 16.0,
                y: 90.0,
                width: 1080.0,
                height: 400.0,
            },
            2.0,
        );
        let value: serde_json::Value = serde_json::from_str(&params).unwrap();
        assert_eq!(value["format"], "png");
        assert_eq!(value["captureBeyondViewport"], true);
        assert_eq!(value["clip"]["x"], 16.0);
        assert_eq!(value["clip"]["width"], 1080.0);
        assert_eq!(value["clip"]["scale"], 2.0);
    }

    #[test]
    fn result_must_be_png() {
        let engine = base64::engine::general_purpose::STANDARD;
        let mut png = PNG_SIGNATURE.to_vec();
        png.extend_from_slice(b"rest");
        let ok = format!(r#"{{"data":"{}"}}"#, engine.encode(&png));
        assert_eq!(decode_result(&ok).unwrap(), png);
        let not_png = format!(r#"{{"data":"{}"}}"#, engine.encode(b"GIF89a"));
        assert_eq!(decode_result(&not_png), Err(CaptureError::NotPng));
        assert_eq!(
            decode_result(r#"{"data":"***"}"#),
            Err(CaptureError::BadResult)
        );
        assert_eq!(
            decode_result(r#"{"other":1}"#),
            Err(CaptureError::BadResult)
        );
        assert_eq!(decode_result("not json"), Err(CaptureError::BadResult));
    }

    #[test]
    fn scale_is_corrected_only_when_width_differs() {
        // 期待どおり（1 px の誤差は許す）
        assert_eq!(corrected_scale(1080.0, 2.0, 2.0, 2160), None);
        assert_eq!(corrected_scale(1080.0, 2.0, 2.0, 2161), None);
        // 表示の拡大率 125 % が掛かった
        let retry = corrected_scale(1080.0, 2.0, 2.0, 2700).unwrap();
        assert!((retry - 1.6).abs() < 1e-9);
        // 先に割って頼んでいれば、撮り直しは要らない
        assert_eq!(corrected_scale(1080.0, 2.0, 1.6, 2160), None);
        // 割った値が違っていた（150 % と聞いたが実際は 100 %）
        let retry = corrected_scale(1080.0, 2.0, 2.0 / 1.5, 1440).unwrap();
        assert!((retry - 2.0).abs() < 1e-9);
        // 幅を読めなかったときは撮り直さない
        assert_eq!(corrected_scale(1080.0, 2.0, 2.0, 0), None);
    }
}
