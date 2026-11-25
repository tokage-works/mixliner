//! options.json の dp の復号。
//!
//! egoroof-blowfish と同じく ECB・ビッグエンディアン。鍵は UTF-8 のバイト列を 72 バイトまで繰り返す。
//! 外部の blowfish クレートは鍵の長さの制限が合わないので使わず、自前で実装している。
//! 鍵（パスワード）と復号した値は、ログにも Debug 出力にも出さない（この型に Debug を付けない）。

use super::blowfish_tables::{P, S};
use crate::jscompat::lenient_b64decode;

/// Blowfish の 1 ブロック（8 バイト）の暗号化と復号。
pub struct Blowfish {
    p: [u32; 18],
    s: [[u32; 256]; 4],
}

impl Blowfish {
    /// 鍵が空なら None（Python 版は ValueError）。
    pub fn new(key: &[u8]) -> Option<Self> {
        if key.is_empty() {
            return None;
        }
        let mut cipher = Blowfish { p: P, s: S };
        // 72 バイトに満たなければ繰り返す（それ以上は先頭の 72 バイトだけ使う）
        let stream: Vec<u8> = (0..72).map(|i| key[i % key.len()]).collect();
        for i in 0..18 {
            let word = u32::from_be_bytes([
                stream[i * 4],
                stream[i * 4 + 1],
                stream[i * 4 + 2],
                stream[i * 4 + 3],
            ]);
            cipher.p[i] ^= word;
        }
        let (mut left, mut right) = (0u32, 0u32);
        for i in (0..18).step_by(2) {
            (left, right) = cipher.encrypt_block(left, right);
            cipher.p[i] = left;
            cipher.p[i + 1] = right;
        }
        for b in 0..4 {
            for i in (0..256).step_by(2) {
                (left, right) = cipher.encrypt_block(left, right);
                cipher.s[b][i] = left;
                cipher.s[b][i + 1] = right;
            }
        }
        Some(cipher)
    }

    fn f(&self, x: u32) -> u32 {
        let s = &self.s;
        let r = s[0][(x >> 24) as usize & 255].wrapping_add(s[1][(x >> 16) as usize & 255]);
        let r = r ^ s[2][(x >> 8) as usize & 255];
        r.wrapping_add(s[3][x as usize & 255])
    }

    pub fn encrypt_block(&self, mut left: u32, mut right: u32) -> (u32, u32) {
        for i in 0..16 {
            left ^= self.p[i];
            right ^= self.f(left);
            std::mem::swap(&mut left, &mut right);
        }
        std::mem::swap(&mut left, &mut right);
        right ^= self.p[16];
        left ^= self.p[17];
        (left, right)
    }

    pub fn decrypt_block(&self, mut left: u32, mut right: u32) -> (u32, u32) {
        for i in (2..=17).rev() {
            left ^= self.p[i];
            right ^= self.f(left);
            std::mem::swap(&mut left, &mut right);
        }
        std::mem::swap(&mut left, &mut right);
        right ^= self.p[1];
        left ^= self.p[0];
        (left, right)
    }

    /// ECB で復号する。長さが 8 の倍数でなければ None。
    pub fn decrypt_ecb(&self, data: &[u8]) -> Option<Vec<u8>> {
        if !data.len().is_multiple_of(8) {
            return None;
        }
        let mut out = Vec::with_capacity(data.len());
        for block in data.as_chunks::<8>().0 {
            let left = u32::from_be_bytes([block[0], block[1], block[2], block[3]]);
            let right = u32::from_be_bytes([block[4], block[5], block[6], block[7]]);
            let (left, right) = self.decrypt_block(left, right);
            out.extend_from_slice(&left.to_be_bytes());
            out.extend_from_slice(&right.to_be_bytes());
        }
        Some(out)
    }
}

/// egoroof-blowfish の NULL パディング除去。末尾の NUL を最大 7 個まで取り除く。
///
/// 末尾 8 バイトがすべて NUL のときは何も取り除かない。data は 8 バイト以上であること。
fn strip_null_padding(data: &[u8]) -> &[u8] {
    let mut count = 0;
    for d in 1..=8 {
        if data[data.len() - d] != 0 {
            count = d - 1;
            break;
        }
    }
    &data[..data.len() - count]
}

/// options.json の dp を復号する。
///
/// base64 -> Blowfish ECB（NULL パディング）-> UTF-8 文字列。失敗時は None。
pub fn decrypt_dp(dp: &str, password: &str) -> Option<String> {
    let data = lenient_b64decode(dp);
    if data.is_empty() || !data.len().is_multiple_of(8) {
        return None;
    }
    let cipher = Blowfish::new(password.as_bytes())?;
    let plain = cipher.decrypt_ecb(&data)?;
    let plain = strip_null_padding(&plain);
    // TextDecoder の fatal モードと同じく不正な UTF-8 は失敗にし、先頭の BOM は取り除く
    let text = std::str::from_utf8(plain).ok()?;
    let text = text.strip_prefix("\u{FEFF}").unwrap_or(text);
    // 念のため末尾の NULL を除去する
    let trimmed = text.trim_end_matches("\0");
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use base64::Engine;

    /// 試験用の暗号化（egoroof-blowfish の ECB + NULL パディングと同じ）。
    pub(crate) fn encrypt_dp(plain: &str, password: &str) -> String {
        let cipher = Blowfish::new(password.as_bytes()).unwrap();
        let mut data = plain.as_bytes().to_vec();
        let pad = 8 - data.len() % 8;
        if pad != 8 {
            data.resize(data.len() + pad, 0);
        }
        let mut out = Vec::new();
        for block in data.as_chunks::<8>().0 {
            let left = u32::from_be_bytes([block[0], block[1], block[2], block[3]]);
            let right = u32::from_be_bytes([block[4], block[5], block[6], block[7]]);
            let (left, right) = cipher.encrypt_block(left, right);
            out.extend_from_slice(&left.to_be_bytes());
            out.extend_from_slice(&right.to_be_bytes());
        }
        base64::engine::general_purpose::STANDARD.encode(out)
    }

    #[test]
    fn standard_test_vector() {
        // Blowfish の標準の試験値：鍵 8 バイトの 0、平文 0 -> 4EF997456198DD78
        let cipher = Blowfish::new(&[0u8; 8]).unwrap();
        assert_eq!(cipher.encrypt_block(0, 0), (0x4EF9_9745, 0x6198_DD78));
        assert_eq!(cipher.decrypt_block(0x4EF9_9745, 0x6198_DD78), (0, 0));
    }

    #[test]
    fn empty_key_is_rejected() {
        assert!(Blowfish::new(&[]).is_none());
        assert_eq!(decrypt_dp("HSNjHbw6xD8=", ""), None);
    }

    #[test]
    fn round_trip() {
        let long = "x".repeat(100);
        for (plain, password) in [
            ("hello", "pw"),
            ("12345678", "pw"),
            ("日本語のテスト値 abc", "パスワード"),
            ("short", long.as_str()),
        ] {
            let dp = encrypt_dp(plain, password);
            assert_eq!(decrypt_dp(&dp, password).as_deref(), Some(plain));
        }
    }

    #[test]
    fn decrypts_ciphertext_made_by_python() {
        // 暗号文は v0.1.0（Python 版）の試験の補助（encrypt_dp）で作った
        let hex_like = "ab".repeat(32);
        let long_password = "x".repeat(100);
        let cases: [(&str, &str, String); 5] = [
            (
                "H89WDO5M7sofz1YM7kzuyh/PVgzuTO7KH89WDO5M7sofz1YM7kzuyh/PVgzuTO7KH89WDO5M7sofz1YM7kzuyg==",
                "dummy-password",
                hex_like,
            ),
            (
                "KiPSbuttJp35RacT5R4GyY8IPAflDq9inGnB1Y47rII=",
                "パスワード",
                "日本語のテスト値 abc".to_string(),
            ),
            ("aCGjcNosDCw=", &long_password, "short".to_string()),
            // 先頭の BOM は取り除く
            ("hRQ2VNWPI9/K3CrZ0WDCNw==", "pw", "bom12345".to_string()),
            ("HSNjHbw6xD8=", "pw", "12345678".to_string()),
        ];
        for (dp, password, expected) in cases {
            assert_eq!(decrypt_dp(dp, password), Some(expected), "{dp}");
        }
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(decrypt_dp("", "pw"), None);
        // 8 の倍数でない長さ
        assert_eq!(decrypt_dp("QUJD", "pw"), None);
        // 別のパスワードでは元の値にならない
        let dp = encrypt_dp("hello world 1234", "pw");
        assert_ne!(
            decrypt_dp(&dp, "other").as_deref(),
            Some("hello world 1234")
        );
    }

    #[test]
    fn null_padding_strip() {
        assert_eq!(strip_null_padding(b"abcde\0\0\0"), b"abcde");
        assert_eq!(strip_null_padding(b"abcdefg\0"), b"abcdefg");
        assert_eq!(strip_null_padding(b"abcdefgh"), b"abcdefgh");
        // 末尾 8 バイトがすべて NUL なら何も取り除かない
        let all_nul = [b"abcdefgh".as_slice(), &[0u8; 8]].concat();
        assert_eq!(strip_null_padding(&all_nul), all_nul.as_slice());
        assert_eq!(strip_null_padding(b"a\0\0\0\0\0\0\0"), b"a");
    }
}
