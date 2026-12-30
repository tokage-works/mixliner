//! mixliner の本体。

/// 画面とログに出す版。開発用の配布では scripts/dist-dev.mjs が `APP_PACK_VERSION` で版を渡す。
pub const VERSION: &str = match option_env!("APP_PACK_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

pub mod app;
pub mod artwork;
mod cache_db;
pub mod capture;
pub mod clipboard;
pub mod export;
mod file_history;
pub mod freeze;
pub mod history;
pub mod host;
pub mod jscompat;
pub mod json_file;
pub mod keys;
pub mod logs;
mod migrate;
pub mod model;
pub mod net;
pub mod ranking;
pub mod rb;
pub mod rewind;
pub mod runtime;
pub mod secure_store;
pub mod serato;
pub mod settings;
pub mod shell;
pub mod source;
mod sync;
pub mod templates;
pub mod timing;
mod traktor;
pub mod update;
mod virtualdj;
pub mod window_state;
