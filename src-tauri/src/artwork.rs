//! アートワークの画像を data URI にして返す。
//!
//! Now Playing の http_server.locate_artwork と同じ確認をする：
//! share 配下に解決できること、実パス（シンボリックリンクを辿った先）も share の中であること、
//! 拡張子が .jpg / .jpeg / .png であること、サイズが上限以下であること。
//! エラーは外に出さず、読めないときは None を返す。

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base64::Engine;

use crate::rb::paths::resolve_artwork_path;

/// data URI にする画像の最大サイズ（2 MiB）
pub const MAX_ARTWORK_BYTES: u64 = 2 * 1024 * 1024;

pub struct ArtworkLoader {
    share_dir: Option<String>,
    /// image_path -> data URI（読めなかったものは None も覚える）
    cache: Mutex<HashMap<String, Option<String>>>,
}

impl ArtworkLoader {
    pub fn new(share_dir: Option<String>) -> Self {
        ArtworkLoader {
            share_dir,
            cache: Mutex::new(HashMap::new()),
        }
    }

    pub fn data_uri(&self, image_path: Option<&str>) -> Option<String> {
        let share_dir = self.share_dir.as_deref().filter(|dir| !dir.is_empty())?;
        let image_path = image_path.filter(|path| !path.is_empty())?;
        if let Some(cached) = self.lock().get(image_path) {
            return cached.clone();
        }
        // 読み込みの間はロックを持たない
        let result = load(share_dir, image_path);
        self.lock().insert(image_path.to_string(), result.clone());
        result
    }

    /// 画像の中身と拡張子（"jpg" か "png"）。data_uri と同じ確認をする。覚えない（書き出しで 1 回ずつ読むため）
    pub fn bytes(&self, image_path: Option<&str>) -> Option<(Vec<u8>, &'static str)> {
        let share_dir = self.share_dir.as_deref().filter(|dir| !dir.is_empty())?;
        let image_path = image_path.filter(|path| !path.is_empty())?;
        let (data, _, extension) = load_bytes(share_dir, image_path)?;
        Some((data, extension))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Option<String>>> {
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// 拡張子から（MIME、書き出すときの拡張子）
fn kind_of(extension: &str) -> Option<(&'static str, &'static str)> {
    match extension.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some(("image/jpeg", "jpg")),
        "png" => Some(("image/png", "png")),
        _ => None,
    }
}

/// Windows の normcase 相当（大文字小文字を区別しない比較のため）
fn normcase(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().to_lowercase())
}

fn load(share_dir: &str, image_path: &str) -> Option<String> {
    let (data, mime, _) = load_bytes(share_dir, image_path)?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(&data);
    Some(format!("data:{mime};base64,{encoded}"))
}

/// 確認を通った画像の（中身、MIME、拡張子）。
fn load_bytes(share_dir: &str, image_path: &str) -> Option<(Vec<u8>, &'static str, &'static str)> {
    let path = resolve_artwork_path(share_dir, image_path)?;
    // 実パス（リンクを辿った先）。なければ読めない
    let real = fs::canonicalize(&path).ok()?;
    let root = fs::canonicalize(share_dir).ok()?;
    let (real_cmp, root_cmp) = (normcase(&real), normcase(&root));
    // share の中のファイルであること（share そのものは不可）
    if !real_cmp.starts_with(&root_cmp) || real_cmp == root_cmp {
        return None;
    }
    let (mime, extension) = kind_of(real.extension()?.to_str()?)?;
    if fs::metadata(&real).ok()?.len() > MAX_ARTWORK_BYTES {
        return None;
    }
    let mut data = Vec::new();
    fs::File::open(&real)
        .ok()?
        .take(MAX_ARTWORK_BYTES + 1)
        .read_to_end(&mut data)
        .ok()?;
    if data.len() as u64 > MAX_ARTWORK_BYTES {
        return None;
    }
    Some((data, mime, extension))
}
