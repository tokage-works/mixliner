//! artwork.rs の試験（架空の share のみ）。

mod common;

use std::fs;
use std::path::PathBuf;

use base64::Engine;
use common::build_fixture;
use mixliner_lib::artwork::{ArtworkLoader, MAX_ARTWORK_BYTES};
use mixliner_lib::rb::paths::share_dir_of;
use tempfile::TempDir;

const ARTWORK: &str = "/PIONEER/Artwork/fix/artwork.png";

fn b64(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

/// 架空の share（PNG が 1 つ入っている）。一時フォルダは返り値と一緒に持つ
fn share() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let db_path = build_fixture(&dir.path().join("fx"), None);
    let share = PathBuf::from(share_dir_of(&db_path.to_string_lossy()));
    (dir, share)
}

fn loader(share: &std::path::Path) -> ArtworkLoader {
    ArtworkLoader::new(Some(share.to_string_lossy().into_owned()))
}

#[test]
fn reads_png_as_data_uri() {
    let (_dir, share) = share();
    let png = fs::read(share.join("PIONEER/Artwork/fix/artwork.png")).unwrap();
    let uri = loader(&share).data_uri(Some(ARTWORK));
    assert_eq!(uri, Some(format!("data:image/png;base64,{}", b64(&png))));
}

#[test]
fn jpeg_extensions() {
    let (_dir, share) = share();
    fs::write(share.join("a.JPG"), b"jpg").unwrap();
    fs::write(share.join("b.jpeg"), b"jpg").unwrap();
    let loader = loader(&share);
    let expected = Some(format!("data:image/jpeg;base64,{}", b64(b"jpg")));
    assert_eq!(loader.data_uri(Some("/a.JPG")), expected);
    assert_eq!(loader.data_uri(Some("/b.jpeg")), expected);
}

#[test]
fn missing_and_outside_are_none() {
    let (_dir, share) = share();
    let loader = loader(&share);
    assert_eq!(
        loader.data_uri(Some("/PIONEER/Artwork/fix/missing.png")),
        None
    );
    assert_eq!(loader.data_uri(Some("/../../outside.png")), None);
    // share の 1 つ上に実在するファイル
    assert!(share.parent().unwrap().join("outside.png").exists());
    assert_eq!(loader.data_uri(Some("/../outside.png")), None);
    assert_eq!(loader.data_uri(Some("/")), None);
}

#[test]
fn wrong_extension_is_none() {
    let (_dir, share) = share();
    fs::write(share.join("x.gif"), b"gif").unwrap();
    fs::write(share.join("y.txt"), b"txt").unwrap();
    let loader = loader(&share);
    assert_eq!(loader.data_uri(Some("/x.gif")), None);
    assert_eq!(loader.data_uri(Some("/y.txt")), None);
}

#[test]
fn size_limit() {
    let (_dir, share) = share();
    let limit = MAX_ARTWORK_BYTES as usize;
    fs::write(share.join("ok.png"), vec![b'0'; limit]).unwrap();
    fs::write(share.join("big.png"), vec![b'0'; limit + 1]).unwrap();
    let loader = loader(&share);
    assert!(loader.data_uri(Some("/ok.png")).is_some());
    assert_eq!(loader.data_uri(Some("/big.png")), None);
}

#[test]
fn empty_inputs_are_none() {
    let (_dir, share) = share();
    assert_eq!(ArtworkLoader::new(None).data_uri(Some(ARTWORK)), None);
    assert_eq!(
        ArtworkLoader::new(Some(String::new())).data_uri(Some(ARTWORK)),
        None
    );
    let loader = loader(&share);
    assert_eq!(loader.data_uri(None), None);
    assert_eq!(loader.data_uri(Some("")), None);
}

#[test]
fn missing_share_dir_is_none() {
    let dir = TempDir::new().unwrap();
    let loader = ArtworkLoader::new(Some(dir.path().join("nope").to_string_lossy().into_owned()));
    assert_eq!(loader.data_uri(Some("/a.png")), None);
}

#[test]
fn results_are_cached() {
    let (_dir, share) = share();
    let loader = loader(&share);
    assert_eq!(loader.data_uri(Some("/c.png")), None);
    fs::write(share.join("c.png"), b"png").unwrap();
    // None も覚える
    assert_eq!(loader.data_uri(Some("/c.png")), None);
    assert!(self::loader(&share).data_uri(Some("/c.png")).is_some());
    let first = loader.data_uri(Some(ARTWORK));
    assert!(first.is_some());
    fs::remove_file(share.join("PIONEER/Artwork/fix/artwork.png")).unwrap();
    assert_eq!(loader.data_uri(Some(ARTWORK)), first);
}

/// 目印の番号は読めた順で、同じ画像には同じ番号。渡していない分だけを取り出せる
#[test]
fn marks_point_at_uris_in_order() {
    let (_dir, share) = share();
    fs::write(share.join("d.png"), b"png").unwrap();
    let loader = loader(&share);
    assert_eq!(loader.mark(Some("/missing.png")), None);
    assert_eq!(loader.mark(None), None);
    let first = loader.data_uri(Some(ARTWORK)).unwrap();
    assert_eq!(
        loader.mark(Some("/d.png")).as_deref(),
        Some("mixliner-artwork:1;")
    );
    assert_eq!(
        loader.mark(Some(ARTWORK)).as_deref(),
        Some("mixliner-artwork:0;")
    );
    let second = loader.data_uri(Some("/d.png")).unwrap();
    assert_eq!(loader.uris_from(0), [first, second.clone()]);
    assert_eq!(loader.uris_from(1), [second]);
    assert!(loader.uris_from(2).is_empty());
    assert!(loader.uris_from(99).is_empty());
}

/// リンクを辿った先が share の外なら読まない（作れる環境だけ）
#[test]
fn symlink_pointing_outside_is_none() {
    let (_dir, share) = share();
    let outside = share.parent().unwrap().join("outside.png");
    let link = share.join("link.png");
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(&outside, &link);
    #[cfg(not(windows))]
    let made = std::os::unix::fs::symlink(&outside, &link);
    if made.is_err() {
        // 権限がなくリンクを作れない環境では確かめられない
        return;
    }
    assert_eq!(loader(&share).data_uri(Some("/link.png")), None);
}
