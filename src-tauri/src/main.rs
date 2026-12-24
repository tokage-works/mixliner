//! 起動。中身は rsr::host にある。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Velopack のインストールとアンインストールのフック。そのときはここで終わるので、何よりも先に呼ぶ
    let restarted = rsr::update::handle_startup();
    rsr::host::run(restarted);
}
