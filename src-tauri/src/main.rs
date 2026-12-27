//! 起動。中身は mixliner_lib::host にある。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Velopack のインストールとアンインストールのフック。そのときはここで終わるので、何よりも先に呼ぶ
    let restarted = mixliner_lib::update::handle_startup();
    mixliner_lib::host::run(restarted);
}
