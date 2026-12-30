//! セトリと Rewind の投稿文。画像の撮影やコピーとは独立に、指定した操作だけを行う。

use serde_json::{json, Value};
use tauri::Url;

use super::{fail, Application};
use crate::logs;

const MAX_URL_BYTES: usize = 30_000;

fn post_text(value: &Value) -> Result<&str, &'static str> {
    let text = value.as_str().ok_or("bad_request")?;
    if text.contains('\0') {
        return Err("bad_request");
    }
    if text.len() > MAX_URL_BYTES {
        return Err("share_too_long");
    }
    Ok(text)
}

/// 開けるのは決めた 2 つの投稿画面だけ。画面から URL、パスや追加のパラメーターは受け取らない。
pub struct ShareLink(Url);

impl ShareLink {
    fn new(share: &Value) -> Result<Self, &'static str> {
        let address = match share.get("service").and_then(Value::as_str) {
            Some("x") => "https://x.com/intent/tweet",
            Some("bluesky") => "https://bsky.app/intent/compose",
            _ => return Err("bad_request"),
        };
        let text = post_text(&share["text"])?;
        // 長い引数をシェルに渡さない。SNS ごとの字数制限や省略は投稿先に任せる。
        let mut url = Url::parse(address).map_err(|_| "bad_request")?;
        url.query_pairs_mut().append_pair("text", text);
        if url.as_str().len() > MAX_URL_BYTES {
            return Err("share_too_long");
        }
        Ok(Self(url))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl Application {
    /// URL と本文はログ、設定、応答に入れない。クリップボードにも触れない。
    pub fn open_share_composer(&self, options: &Value) -> Value {
        let link = match ShareLink::new(options) {
            Ok(link) => link,
            Err(reason) => return fail(reason),
        };
        if self.host.open_composer(&link).is_err() {
            logs::failure("share.open", Some("OSError"));
            return fail("share_failed");
        }
        json!({"ok": true})
    }

    pub fn copy_share_text(&self, value: &Value) -> Value {
        let text = match post_text(value) {
            Ok(text) if text.trim().is_empty() => return fail("bad_request"),
            Ok(text) => text,
            Err(reason) => return fail(reason),
        };
        if self.host.copy_text(text).is_err() {
            logs::failure("share.copy_text", Some("OSError"));
            return fail("clipboard");
        }
        json!({"ok": true})
    }
}
