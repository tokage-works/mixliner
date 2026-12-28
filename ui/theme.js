"use strict";

// 画面の明るさを <html data-theme="light|dark"> に付ける。最初の描画より前に決めるため、<head> で読む。
// 決めるのは Rust 側（host.rs の THEME）。WebView2 の InPrivate は、アプリが指定した明るさを
// prefers-color-scheme に反映しないので、CSS と JS は data-theme だけを見る。
// 開いている間に変わると Rust 側が書き換え、読み直しても戻らないよう sessionStorage にも残す。
document.documentElement.dataset.theme =
  sessionStorage.getItem("theme") ?? window.__MIXLINER_THEME__ ?? "light";
