//! JSON とバイナリの保存。途中で落ちても壊れないよう、一時ファイルを経由して置き換える。
//!
//! ファイルは常にバイト列で扱い、UTF-8 を明示する。

use std::fs;
use std::io::{self, Write};
use std::path::Path;

/// 一時ファイル名に付ける 8 桁の 16 進（4 バイトの乱数）。
fn random_suffix() -> io::Result<String> {
    let mut bytes = [0u8; 4];
    getrandom::fill(&mut bytes).map_err(|err| io::Error::other(err.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// 同じフォルダの一時ファイルへ書いてから置き換える。失敗したら一時ファイルを消してエラーを返す。
///
/// 文字列は UTF-8 のバイト列として書く。
pub fn write_file_atomic(path: impl AsRef<Path>, data: impl AsRef<[u8]>) -> io::Result<()> {
    let target = path.as_ref();
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let name = target
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "ファイル名がありません"))?
        .to_string_lossy();
    let temp = target.with_file_name(format!("{name}.{}.tmp", random_suffix()?));
    // rename の前に中身をディスクへ書き切る（停電で空のファイルが残らないように）
    let result = write_synced(&temp, data.as_ref()).and_then(|()| fs::rename(&temp, target));
    if result.is_err() {
        // 一時ファイルの削除に失敗しても、元のエラーを返す
        let _ = fs::remove_file(&temp);
    }
    result
}

/// 新しいファイルを作って書き、ディスクへ書き切る。
fn write_synced(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = fs::File::create(path)?;
    file.write_all(data)?;
    file.sync_all()
}

/// `read_json_detailed` の結果。
#[derive(Debug, Clone, PartialEq)]
pub enum JsonRead {
    /// ファイルがない
    Missing,
    /// ファイルはあるが読めない（ロックや権限など）
    Unreadable,
    /// 読めたが、UTF-8 でない、または JSON として読めない
    Invalid,
    Value(serde_json::Value),
}

/// JSON を読み、失敗の種類を分けて返す。先頭の UTF-8 BOM は飛ばす。
pub fn read_json_detailed(path: impl AsRef<Path>) -> JsonRead {
    let bytes = match fs::read(path.as_ref()) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return JsonRead::Missing,
        Err(_) => return JsonRead::Unreadable,
    };
    let body = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let Ok(text) = std::str::from_utf8(body) else {
        return JsonRead::Invalid;
    };
    match serde_json::from_str(text) {
        Ok(value) => JsonRead::Value(value),
        Err(_) => JsonRead::Invalid,
    }
}

/// JSON を読む。どんな失敗でも None を返す。BOM があると失敗する（Node と同じ）。
///
/// NaN と Infinity は JS の JSON.parse と同じく受け付けない（serde_json も受け付けない）。
pub fn read_json(path: impl AsRef<Path>) -> Option<serde_json::Value> {
    let bytes = fs::read(path.as_ref()).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    serde_json::from_str(&text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn write_and_read_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("a.json");
        write_file_atomic(&path, "{\"a\": \"日本語\"}").unwrap();
        assert_eq!(fs::read(&path).unwrap(), "{\"a\": \"日本語\"}".as_bytes());
        assert_eq!(read_json(&path), Some(json!({"a": "日本語"})));
        // 上書きできて、一時ファイルが残らない
        write_file_atomic(&path, b"[1]").unwrap();
        assert_eq!(read_json(&path), Some(json!([1])));
        let names: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["a.json".to_string()]);
    }

    #[test]
    fn failed_write_removes_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        // 置き換え先がフォルダだと rename が失敗する
        let target = dir.path().join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("keep"), b"x").unwrap();
        assert!(write_file_atomic(&target, "data").is_err());
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["target".to_string()]);
    }

    #[test]
    fn read_json_failures_are_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.json");
        assert_eq!(read_json(&path), None);
        fs::write(&path, b"\xEF\xBB\xBF{}").unwrap();
        assert_eq!(read_json(&path), None);
        for bad in ["NaN", "[Infinity]", "[-Infinity]", "{", "", "{\"a\":1,}"] {
            fs::write(&path, bad.as_bytes()).unwrap();
            assert_eq!(read_json(&path), None, "{bad:?}");
        }
        fs::write(&path, b"\xFF\xFE").unwrap();
        assert_eq!(read_json(&path), None);
        fs::write(&path, b" {\"a\": [1, 2.5, null]} \n").unwrap();
        assert_eq!(read_json(&path), Some(json!({"a": [1, 2.5, null]})));
        assert_eq!(read_json(dir.path()), None);
    }

    #[test]
    fn read_json_detailed_kinds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.json");
        assert_eq!(read_json_detailed(&path), JsonRead::Missing);
        fs::write(&path, b"\xEF\xBB\xBF{\"a\":1}").unwrap();
        assert_eq!(read_json_detailed(&path), JsonRead::Value(json!({"a": 1})));
        fs::write(&path, b"{").unwrap();
        assert_eq!(read_json_detailed(&path), JsonRead::Invalid);
        fs::write(&path, b"\xFF\xFE").unwrap();
        assert_eq!(read_json_detailed(&path), JsonRead::Invalid);
        assert_eq!(read_json_detailed(dir.path()), JsonRead::Unreadable);
    }

    #[test]
    fn write_replaces_existing_without_temp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        write_file_atomic(&path, b"old").unwrap();
        write_file_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
