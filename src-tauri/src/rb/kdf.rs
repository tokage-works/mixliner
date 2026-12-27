//! SQLCipher の鍵の導出を、メモリの中で 1 回で済ませる。
//!
//! `PRAGMA key` にパスフレーズを渡すと、SQLCipher は開くたびに PBKDF2-HMAC-SHA512 を
//! 256,000 回まわす（master.db を読むたびに数十 ms）。このアプリは読むたびに開いて閉じるので、
//! 同じ計算を自分で 1 回だけ行い、2 回目からは導いた鍵をそのまま渡す（SQLCipher の raw key の形
//! `x'<64 桁の 16 進>'`）。塩はファイルの先頭の 16 バイトで、どちらの渡し方でも SQLCipher が同じものを使う。
//!
//! 導いた鍵はパスフレーズと同じ秘密として扱う。メモリの中だけに持ち、ファイル、ログ、エラーに出さない
//! （Debug も付けない）。

use std::fs::File;
use std::io::Read;
use std::sync::Mutex;

use crate::sync::lock;

/// 塩の長さ（SQLCipher の既定。ファイルの先頭にある）
const SALT_BYTES: usize = 16;
/// 導く鍵の長さ（AES-256）
const KEY_BYTES: usize = 32;
/// SQLCipher 4 の既定の回数
#[cfg(windows)]
const ITERATIONS: u64 = 256_000;

type Salt = [u8; SALT_BYTES];
type DerivedKey = [u8; KEY_BYTES];

/// 最後に導いた鍵。塩とパスフレーズが同じ間だけ使う
struct Entry {
    salt: Salt,
    passphrase: String,
    key: DerivedKey,
}

/// 導いた鍵を 1 つだけ覚える。
struct KeyCache {
    entry: Mutex<Option<Entry>>,
}

impl KeyCache {
    const fn new() -> Self {
        KeyCache {
            entry: Mutex::new(None),
        }
    }

    /// 覚えている鍵。無ければ derive で導いて覚える。導く間はロックを持たない。
    fn get(
        &self,
        salt: &Salt,
        passphrase: &str,
        derive: impl FnOnce(&str, &Salt) -> Option<DerivedKey>,
    ) -> Option<DerivedKey> {
        if let Some(entry) = lock(&self.entry).as_ref() {
            if entry.salt == *salt && entry.passphrase == passphrase {
                return Some(entry.key);
            }
        }
        let key = derive(passphrase, salt)?;
        *lock(&self.entry) = Some(Entry {
            salt: *salt,
            passphrase: passphrase.to_string(),
            key,
        });
        Some(key)
    }
}

static CACHE: KeyCache = KeyCache::new();

/// path の DB を passphrase で開くときに `PRAGMA key` に渡す値。
///
/// 塩を読めない、導けない、もう raw key の形になっているときは、passphrase をそのまま返す
/// （導くのは SQLCipher に任せる。遅いだけで結果は同じ）。
pub(super) fn pragma_key(path: &str, passphrase: &str) -> String {
    raw_key(&CACHE, path, passphrase).unwrap_or_else(|| passphrase.to_string())
}

fn raw_key(cache: &KeyCache, path: &str, passphrase: &str) -> Option<String> {
    // 空の鍵は SQLCipher が「鍵なし」として扱う。raw key の形は、そのまま渡せば導出が起きない
    if passphrase.is_empty() || passphrase.starts_with("x'") || passphrase.starts_with("X'") {
        return None;
    }
    let salt = read_salt(path)?;
    let key = cache.get(&salt, passphrase, derive)?;
    let hex: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
    Some(format!("x'{hex}'"))
}

/// ファイルの先頭の 16 バイト。読むだけで、SQLite のロックにも触らない。
fn read_salt(path: &str) -> Option<Salt> {
    let mut salt = [0u8; SALT_BYTES];
    File::open(path).ok()?.read_exact(&mut salt).ok()?;
    Some(salt)
}

/// SQLCipher と同じ PBKDF2-HMAC-SHA512。
#[cfg(windows)]
fn derive(passphrase: &str, salt: &Salt) -> Option<DerivedKey> {
    use windows::Win32::Security::Cryptography::{
        BCryptDeriveKeyPBKDF2, BCRYPT_HMAC_SHA512_ALG_HANDLE,
    };
    let mut key = [0u8; KEY_BYTES];
    // 渡すのはこの関数の中で生きているスライスだけ。長さは windows クレートがスライスから渡す
    let status = unsafe {
        BCryptDeriveKeyPBKDF2(
            BCRYPT_HMAC_SHA512_ALG_HANDLE,
            Some(passphrase.as_bytes()),
            Some(salt),
            ITERATIONS,
            &mut key,
            0,
        )
    };
    status.is_ok().then_some(key)
}

#[cfg(not(windows))]
fn derive(_passphrase: &str, _salt: &Salt) -> Option<DerivedKey> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn same_salt_and_passphrase_are_derived_once() {
        let cache = KeyCache::new();
        let calls = Cell::new(0u8);
        let derive = |_: &str, _: &Salt| {
            calls.set(calls.get() + 1);
            Some([calls.get(); KEY_BYTES])
        };
        let (a, b) = ([1u8; SALT_BYTES], [2u8; SALT_BYTES]);
        assert_eq!(cache.get(&a, "p", derive), Some([1; KEY_BYTES]));
        assert_eq!(cache.get(&a, "p", derive), Some([1; KEY_BYTES]));
        assert_eq!(calls.get(), 1);
        // 塩（別の DB、作り直した DB）かパスフレーズが変われば導き直す
        assert_eq!(cache.get(&b, "p", derive), Some([2; KEY_BYTES]));
        assert_eq!(cache.get(&b, "q", derive), Some([3; KEY_BYTES]));
        assert_eq!(cache.get(&b, "q", derive), Some([3; KEY_BYTES]));
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn failed_derivation_is_not_remembered() {
        let cache = KeyCache::new();
        let salt = [1u8; SALT_BYTES];
        assert_eq!(cache.get(&salt, "p", |_, _| None), None);
        assert_eq!(
            cache.get(&salt, "p", |_, _| Some([7; KEY_BYTES])),
            Some([7; KEY_BYTES])
        );
    }

    #[test]
    fn falls_back_to_the_passphrase() {
        // ファイルが無い、短すぎる、もう raw key の形
        assert_eq!(pragma_key("C:/no-such-dir-mixliner/master.db", "p"), "p");
        let dir = tempfile::tempdir().unwrap();
        let short = dir.path().join("short.db");
        std::fs::write(&short, b"123").unwrap();
        assert_eq!(pragma_key(&short.to_string_lossy(), "p"), "p");
        let long = dir.path().join("long.db");
        std::fs::write(&long, [0u8; 64]).unwrap();
        assert_eq!(pragma_key(&long.to_string_lossy(), "x'00'"), "x'00'");
        assert_eq!(pragma_key(&long.to_string_lossy(), ""), "");
    }

    #[cfg(windows)]
    #[test]
    fn derived_key_has_the_raw_key_form() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("salt.db");
        std::fs::write(&path, [0u8; 64]).unwrap();
        let key = pragma_key(&path.to_string_lossy(), "p");
        assert_eq!(key.len(), 2 * KEY_BYTES + 3);
        assert!(key.starts_with("x'") && key.ends_with('\''));
    }
}
