//! dp と asar のパスワードから鍵の候補を作る。
//!
//! 復号した値（鍵の候補）はログにも出さない。

use super::asar_password::{extract_passwords_from_bytes, find_asar_files};
use super::blowfish::decrypt_dp;
use crate::rb::paths::{current_env, read_options, PlatformEnv};

/// options.json の dp と asar 内パスワードの全組み合わせを復号して候補にする（重複なし、出てきた順）。
pub fn candidates_from_options(
    get_dp: &dyn Fn() -> Option<String>,
    list_asar: &dyn Fn() -> Vec<String>,
    read_file: &dyn Fn(&str) -> std::io::Result<Vec<u8>>,
) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    // dp が無ければ約 109MB の asar は読まない
    let Some(dp) = get_dp().filter(|dp| !dp.is_empty()) else {
        return result;
    };
    for file in list_asar() {
        // 読めないファイルは飛ばす
        let Ok(bytes) = read_file(&file) else {
            continue;
        };
        for password in extract_passwords_from_bytes(&bytes) {
            if let Some(key) = decrypt_dp(&dp, &password) {
                if !result.contains(&key) {
                    result.push(key);
                }
            }
        }
    }
    result
}

/// 実環境（options.json、Program Files、ファイル）に接続した候補取得。
pub fn default_option_candidates() -> Vec<String> {
    let env = current_env();
    let program_files = std::env::var("ProgramFiles").unwrap_or_default();
    option_candidates_in(&env, &program_files)
}

/// env の options.json と、program_files の下の asar から候補を作る（ファイルは実際に読む）。
/// source.rs が試験用の env で使うので、環境変数は読まずに引数で受ける。
pub fn option_candidates_in(env: &PlatformEnv, program_files: &str) -> Vec<String> {
    candidates_from_options(
        &|| read_options(env).and_then(|options| options.get("dp").cloned()),
        &|| find_asar_files(&env.platform, program_files),
        &|path| std::fs::read(path),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rb::key::blowfish::tests::encrypt_dp;
    use std::cell::Cell;
    use std::collections::HashMap;

    fn asar_with(passwords: &[&str]) -> Vec<u8> {
        let mut data = b"\x00junk".to_vec();
        for password in passwords {
            data.extend_from_slice(format!("pass: \"{password}\";").as_bytes());
        }
        data
    }

    #[test]
    fn combines_dp_with_every_password_in_every_file() {
        let plain = "ab".repeat(32);
        let other = "cd".repeat(32);
        let dp = encrypt_dp(&plain, "pw-right");
        let files: HashMap<&str, Vec<u8>> = HashMap::from([
            ("one.asar", asar_with(&["pw-wrong", "pw-right"])),
            ("two.asar", asar_with(&["pw-right", "pw-wrong2"])),
            ("three.asar", asar_with(&["pw-right"])),
        ]);
        let found = candidates_from_options(
            &|| Some(dp.clone()),
            &|| {
                vec![
                    "one.asar".to_string(),
                    "missing.asar".to_string(),
                    "two.asar".to_string(),
                ]
            },
            &|path| {
                files
                    .get(path)
                    .cloned()
                    .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
            },
        );
        // 間違ったパスワードは、たまたま UTF-8 として読めても候補になりうるが、正しい値は 1 回だけ入る
        assert_eq!(found.iter().filter(|key| **key == plain).count(), 1);
        assert!(!found.contains(&other));

        // 別の dp なら別の値
        let dp2 = encrypt_dp(&other, "pw-wrong2");
        let found = candidates_from_options(
            &|| Some(dp2.clone()),
            &|| vec!["two.asar".to_string()],
            &|path| Ok(files[path].clone()),
        );
        assert!(found.contains(&other));
    }

    #[test]
    fn does_not_read_asar_without_dp() {
        let listed = Cell::new(0);
        for dp in [None, Some(String::new())] {
            let found = candidates_from_options(
                &|| dp.clone(),
                &|| {
                    listed.set(listed.get() + 1);
                    vec!["a.asar".to_string()]
                },
                &|_| panic!("dp がないときは asar を読まない"),
            );
            assert!(found.is_empty());
        }
        assert_eq!(listed.get(), 0);
    }

    #[test]
    fn no_asar_gives_no_candidates() {
        let found =
            candidates_from_options(&|| Some("HSNjHbw6xD8=".to_string()), &Vec::new, &|_| {
                panic!("読む対象がない")
            });
        assert!(found.is_empty());
    }
}
