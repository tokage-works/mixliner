use std::fmt::Write as _;
use std::path::PathBuf;

fn main() {
    embed_templates();
    // tauri-build はアイコンの変更を見ないので、変えたら作り直させる
    println!("cargo:rerun-if-changed=../resources/app.ico");
    embed_build_info();
    silence_openssl_pdb_warning();
    // 画面から呼べる関数を、ウィンドウごとの権限（capabilities）で制限できるように宣言する
    let attributes =
        tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(&[
            "get_status",
            "list_sessions",
            "list_tracks",
            "copy_export",
            "save_export",
            "submit_key",
            "get_settings",
            "set_settings",
            "open_preview",
            "open_ranking",
            "open_template_manager",
            "manage_template",
            "templates_changed",
            "apply_update",
            "export_bundle",
            "import_bundle",
            "close_bundle",
            "list_library",
            "open_library",
            "delete_library",
            "open_link",
            "quit",
            "get_preview",
            "update_preview_layout",
            "save_preview_image",
            "copy_preview_image",
            "freeze_preview",
            "save_preview_html",
            "edit_preview",
            "set_preview_typing",
            "copy_preview_export",
            "save_preview_export",
            "get_ranking",
            "open_ranking_day",
            "update_ranking_layout",
            "copy_ranking_text",
            "save_ranking_image",
            "copy_ranking_image",
            "freeze_ranking",
            "get_templates",
            "show_template",
            "copy_template_prompt",
            "save_template_prompt",
            "copy_template_html",
            "save_template_html",
            "pick_template_file",
            "check_template",
            "copy_fix_prompt",
            "save_template",
            "rename_template",
            "delete_template",
            "open_templates_folder",
        ]));
    tauri_build::try_build(attributes).expect("tauri-build に失敗しました");
}

/// 配布用のビルド（scripts/build-release.mjs）が渡すビルドの情報（JSON。ビルド日時、コミット、未コミットの変更の有無）を
/// exe に入れる。アプリは env!("MIXLINER_BUILD_INFO") で読む。渡されないビルド（npm run dev、テスト）では空にする。
fn embed_build_info() {
    println!("cargo:rerun-if-env-changed=MIXLINER_BUILD_INFO");
    let info = std::env::var("MIXLINER_BUILD_INFO").unwrap_or_default();
    println!("cargo:rustc-env=MIXLINER_BUILD_INFO={info}");
}

/// 同梱してビルドした OpenSSL のライブラリは、ビルド先に置かれないデバッグ情報（ossl_static.pdb）を
/// 参照している。そのため MSVC のリンカーが、オブジェクトごとに LNK4099（PDB が見つからない）を出す。
/// OpenSSL の中をデバッグすることはないので、この警告だけを止める（exe、例、試験のすべて）。
fn silence_openssl_pdb_warning() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/ignore:4099");
    }
}

/// 同梱のテンプレート（templates/ の setlist と rewind の *.html）をすべて exe に埋め込むための一覧を作る。
/// フォルダに置いた .html は、名前を書き足さなくても同梱される。
fn embed_templates() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let mut code = String::new();
    code.push_str(&template_list(&manifest, "setlist", "BUNDLED_TEMPLATES"));
    code.push_str(&template_list(
        &manifest,
        "rewind",
        "BUNDLED_REWIND_TEMPLATES",
    ));
    let out =
        PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("bundled_templates.rs");
    std::fs::write(out, code).expect("bundled_templates.rs を書けません");
}

/// templates/<kind> の .html を、名前の順に並べた定数 `constant` のコードにする。
fn template_list(manifest: &std::path::Path, kind: &str, constant: &str) -> String {
    let folder = manifest.join("..").join("templates").join(kind);
    println!("cargo:rerun-if-changed={}", folder.display());
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .unwrap_or_else(|_| panic!("templates/{kind} を読めません"))
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            let is_html = path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("html"));
            if !path.is_file() || !is_html {
                return None;
            }
            path.file_stem()?.to_str().map(str::to_string)
        })
        .collect();
    names.sort();
    let mut code = format!("pub const {constant}: &[(&str, &str)] = &[");
    code.push(char::from(10));
    for name in &names {
        println!(
            "cargo:rerun-if-changed={}",
            folder.join(format!("{name}.html")).display()
        );
        let path = format!("/../templates/{kind}/{name}.html");
        writeln!(
            code,
            "    ({name:?}, include_str!(concat!(env!({:?}), {path:?}))),",
            "CARGO_MANIFEST_DIR"
        )
        .expect("write");
    }
    writeln!(code, "];").expect("write");
    code
}
