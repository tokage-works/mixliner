//! 秘密情報を Windows の DPAPI で暗号化してファイルに保存する。平文では保存しない。
//!
//! entropy は v0.1.0（Python 版）と同じバイト列。Python 版が保存した key.dpapi をそのまま読める。
//! 値（鍵）はログにもエラーにも出さない。

use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

/// v0.1.0（Python 版）と同じ entropy。ほかのツールの key.dpapi とは共有しない
const ENTROPY: &[u8] = b"rekordbox-setlist-recorder";

/// 1 つの秘密情報を保存する場所。画面側のテストで差し替えられるようにする。
pub trait KeyStore: Send + Sync {
    /// この環境で暗号化を使えるか。
    fn is_encryption_available(&self) -> bool;
    fn exists(&self) -> bool;
    /// 読めなければ None。理由は問わない。
    fn load(&self) -> Option<String>;
    /// 保存できたら true。暗号化が使えなければ何も書かない。
    fn save(&self, value: &str) -> bool;
    fn clear(&self);
}

/// 1 つの秘密情報を 1 つのファイルに保存する。
pub struct SecureStore {
    path: PathBuf,
}

impl SecureStore {
    pub fn new(path: PathBuf) -> Self {
        SecureStore { path }
    }
}

/// この環境で暗号化を使えるか（Windows だけ）。
fn is_available() -> bool {
    cfg!(windows)
}

#[cfg(windows)]
mod dpapi {
    use super::ENTROPY;
    use std::io;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    fn blob(data: &[u8]) -> io::Result<CRYPT_INTEGER_BLOB> {
        let len = u32::try_from(data.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "データが大きすぎます"))?;
        Ok(CRYPT_INTEGER_BLOB {
            cbData: len,
            pbData: data.as_ptr().cast_mut(),
        })
    }

    /// 出力の blob を Vec に写し、Windows 側のメモリを解放する。
    ///
    /// # Safety
    /// `output` は DPAPI が成功して返したもの（まだ解放していない）であること。
    unsafe fn take_output(output: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        let bytes = if output.pbData.is_null() {
            Vec::new()
        } else {
            // 安全性：DPAPI が cbData バイトぶんの領域を返している
            unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec()
        };
        if !output.pbData.is_null() {
            // 安全性：DPAPI が LocalAlloc で確保した領域
            unsafe {
                let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
            }
        }
        bytes
    }

    pub fn protect(data: &[u8]) -> io::Result<Vec<u8>> {
        let source = blob(data)?;
        let entropy = blob(ENTROPY)?;
        let mut output = CRYPT_INTEGER_BLOB::default();
        // 安全性：source と entropy は呼び出しの間だけ有効な借用を指す。output は自前の変数
        let result = unsafe {
            CryptProtectData(
                &source,
                PCWSTR::null(),
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if result.is_err() {
            return Err(io::Error::other("暗号化に失敗しました"));
        }
        // 安全性：成功したので output は DPAPI が確保した領域
        Ok(unsafe { take_output(output) })
    }

    pub fn unprotect(data: &[u8]) -> io::Result<Vec<u8>> {
        let source = blob(data)?;
        let entropy = blob(ENTROPY)?;
        let mut output = CRYPT_INTEGER_BLOB::default();
        // 安全性：protect と同じ
        let result = unsafe {
            CryptUnprotectData(
                &source,
                None,
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if result.is_err() {
            return Err(io::Error::other("復号に失敗しました"));
        }
        // 安全性：成功したので output は DPAPI が確保した領域
        Ok(unsafe { take_output(output) })
    }
}

#[cfg(not(windows))]
mod dpapi {
    use std::io;

    pub fn protect(_data: &[u8]) -> io::Result<Vec<u8>> {
        Err(io::Error::other("暗号化は Windows だけで使えます"))
    }

    pub fn unprotect(_data: &[u8]) -> io::Result<Vec<u8>> {
        Err(io::Error::other("復号は Windows だけで使えます"))
    }
}

/// データを現在のユーザーに結びつけて暗号化する。
pub fn protect(data: &[u8]) -> io::Result<Vec<u8>> {
    dpapi::protect(data)
}

/// protect の逆。失敗すると Err。
pub fn unprotect(data: &[u8]) -> io::Result<Vec<u8>> {
    dpapi::unprotect(data)
}

/// 同じフォルダの一時ファイルに書く。名前は ファイル名、乱数、tmp をピリオドでつないだもの。
fn write_temp(path: &std::path::Path, data: &[u8]) -> io::Result<PathBuf> {
    let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut last_error = io::Error::other("一時ファイルを作れません");
    for _ in 0..8 {
        let mut random = [0u8; 4];
        getrandom::fill(&mut random).map_err(|_| io::Error::other("乱数を作れません"))?;
        let suffix: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let temp = parent.join(format!("{name}.{suffix}.tmp"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
        {
            Ok(mut file) => {
                if let Err(err) = file.write_all(data).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&temp);
                    return Err(err);
                }
                return Ok(temp);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => last_error = err,
            Err(err) => return Err(err),
        }
    }
    Err(last_error)
}

impl KeyStore for SecureStore {
    fn is_encryption_available(&self) -> bool {
        is_available()
    }

    fn exists(&self) -> bool {
        self.path.is_file()
    }

    fn load(&self) -> Option<String> {
        if !is_available() {
            return None;
        }
        let encrypted = fs::read(&self.path).ok()?;
        let plain = unprotect(&encrypted).ok()?;
        String::from_utf8(plain).ok()
    }

    fn save(&self, value: &str) -> bool {
        if !is_available() {
            return false;
        }
        let Ok(encrypted) = protect(value.as_bytes()) else {
            return false;
        };
        if let Some(parent) = self.path.parent() {
            if fs::create_dir_all(parent).is_err() {
                return false;
            }
        }
        let Ok(temp) = write_temp(&self.path, &encrypted) else {
            return false;
        };
        if fs::rename(&temp, &self.path).is_err() {
            let _ = fs::remove_file(&temp);
            return false;
        }
        true
    }

    fn clear(&self) {
        // 無いファイルは何もしない（Python 版の FileNotFoundError と同じ）
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protect_round_trip() {
        let plain = "dummy-value-日本語".as_bytes();
        let encrypted = protect(plain).unwrap();
        assert_ne!(encrypted.as_slice(), plain);
        assert_eq!(unprotect(&encrypted).unwrap(), plain);
        // 空のデータも往復できる
        assert_eq!(unprotect(&protect(b"").unwrap()).unwrap(), b"");
    }

    #[test]
    fn broken_data_fails_to_unprotect() {
        assert!(unprotect(b"not a dpapi blob").is_err());
    }

    #[test]
    fn store_save_load_clear() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("key.dpapi");
        let store = SecureStore::new(path.clone());
        assert!(store.is_encryption_available());
        assert!(!store.exists());
        assert_eq!(store.load(), None);
        assert!(store.save("dummy-1"));
        assert!(store.exists());
        assert_eq!(store.load().as_deref(), Some("dummy-1"));
        // 上書き。一時ファイルは残らない
        assert!(store.save("dummy-2"));
        assert_eq!(store.load().as_deref(), Some("dummy-2"));
        let names: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["key.dpapi".to_string()]);
        // 平文では保存しない
        let raw = fs::read(&path).unwrap();
        assert!(!raw.windows(7).any(|w| w == b"dummy-2"));
        store.clear();
        assert!(!store.exists());
        // 無くても失敗しない
        store.clear();
    }

    #[test]
    fn load_returns_none_for_broken_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.dpapi");
        fs::write(&path, b"broken").unwrap();
        let store = SecureStore::new(path);
        assert!(store.exists());
        assert_eq!(store.load(), None);
    }

    #[test]
    fn save_fails_when_parent_is_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("file");
        fs::write(&blocker, b"x").unwrap();
        let store = SecureStore::new(blocker.join("key.dpapi"));
        assert!(!store.save("dummy"));
    }
}
