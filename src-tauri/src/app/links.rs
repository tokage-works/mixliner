//! About（「rekordbox Setlist Recorder について」）に出す制作者のリンク。開く URL はここに固定し、画面からは種類だけを受け取る
//! （任意の URL やファイルを開けるようにしない）。README の「作った人」と同じ（tests/guards.rs が確かめる）。

use serde_json::{json, Value};

use super::{fail, Application};
use crate::logs;

/// 画面が渡す種類と、開く URL。ツールのページは更新の取得元（Cargo.toml の repository）と同じ
pub const LINKS: &[(&str, &str)] = &[
    ("site", "https://tokage-lab.com/"),
    ("github", env!("CARGO_PKG_REPOSITORY")),
    ("x", "https://x.com/vrctokage"),
    ("booth", "https://tokageworks.booth.pm/"),
];

impl Application {
    /// 種類で決まるページを既定のブラウザで開く。
    pub fn open_link(&self, kind: &Value) -> Value {
        let url = kind
            .as_str()
            .and_then(|kind| LINKS.iter().find(|(name, _)| *name == kind))
            .map(|(_, url)| *url);
        let Some(url) = url else {
            return fail("bad_request");
        };
        if self.host.open_url(url).is_err() {
            logs::failure("link.open", Some("OSError"));
            return fail("link_failed");
        }
        json!({"ok": true})
    }
}
