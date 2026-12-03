// メイン画面（app.js）とセトリ編集・画像化（preview.js）で共通の処理。各画面の HTML で、その画面の JS より前に読む。
// 次のものは各画面の JS で定義し、呼ばれたときに参照する：
// - REASONS（reasonText が使う。COMMON_REASONS を展開して、その画面だけの項目を足す）
"use strict";

// 両方の画面で同じ文を出す reason。同じ reason でも画面ごとに文が違うものは各画面の REASONS に置く
const COMMON_REASONS = {
  bad_request: "要求が正しくありません。",
  db_unreadable: "データベースを読めませんでした。rekordbox の更新中か、ファイルのアクセス権を確認してください。",
  clipboard: "クリップボードに書き込めませんでした。",
  write_failed: "ファイルを書き込めませんでした。",
  internal: "処理に失敗しました。詳しくはログを確認してください。",
};

const $ = (id) => document.getElementById(id);

// 引数は位置の配列のまま渡す（Rust 側が名前ごとに受け取る）
async function call(name, ...args) {
  const core = window.__TAURI__ && window.__TAURI__.core;
  if (!core || typeof core.invoke !== "function") {
    return { ok: false, reason: "internal" };
  }
  try {
    return await core.invoke(name, { args });
  } catch {
    return { ok: false, reason: "internal" };
  }
}

function reasonText(reason) {
  return REASONS[reason] || REASONS.internal;
}

// ---- ブラウザの既定の動き ----

// IME で変換中のキー入力か（変換の確定の Enter や取り消しの Esc を、画面の操作と取り違えないため）
function isImeKey(event) {
  return event.isComposing || event.keyCode === 229;
}

// WebView の既定の動き（戻る・進む、自動スクロール、拡大、ドラッグ）を止める。起動時に 1 回呼ぶ
function guardBrowserBehavior() {
  // マウスの戻る・進むのボタン
  for (const type of ["mousedown", "mouseup"]) {
    window.addEventListener(
      type,
      (event) => {
        if (event.button === 3 || event.button === 4) event.preventDefault();
      },
      true,
    );
  }
  // 中ボタン（自動スクロールを出さない）
  window.addEventListener(
    "mousedown",
    (event) => {
      if (event.button === 1) event.preventDefault();
    },
    true,
  );
  window.addEventListener(
    "auxclick",
    (event) => {
      if (event.button === 1) event.preventDefault();
    },
    true,
  );
  // Ctrl + ホイールの拡大。ネイティブ側でも拡大は止めているが念のため
  window.addEventListener(
    "wheel",
    (event) => {
      if (event.ctrlKey) event.preventDefault();
    },
    { passive: false },
  );
  // 要素のドラッグ（入力欄の中の文字のドラッグは残す）
  window.addEventListener("dragstart", (event) => {
    if (!(event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement)) {
      event.preventDefault();
    }
  });
}

// ---- トースト ----

let toastTimer = 0;

// トーストに箇条書きで出す警告の数
const TOAST_WARNING_LIMIT = 10;

function showToast(message, warnings, isError) {
  const toast = $("toast");
  toast.textContent = "";
  toast.classList.toggle("is-error", Boolean(isError));
  const p = document.createElement("p");
  p.textContent = message;
  toast.append(p);
  if (warnings.length) {
    const list = document.createElement("ul");
    // 多いときは先頭の数件だけ出し、残りは件数にまとめる
    for (const warning of warnings.slice(0, TOAST_WARNING_LIMIT)) {
      const item = document.createElement("li");
      item.textContent = warning;
      list.append(item);
    }
    if (warnings.length > TOAST_WARNING_LIMIT) {
      const item = document.createElement("li");
      item.textContent = `ほか ${warnings.length - TOAST_WARNING_LIMIT} 件`;
      list.append(item);
    }
    toast.append(list);
  }
  toast.hidden = false;
  clearTimeout(toastTimer);
  // 警告があるときは読む時間を長くとる。クリックでも閉じる（bindToast）
  toastTimer = setTimeout(() => (toast.hidden = true), warnings.length || isError ? 12000 : 4000);
}

// トーストをクリックで閉じる。文字を選んだとき（写すため）は閉じない。起動時に 1 回呼ぶ
function bindToast() {
  $("toast").addEventListener("click", () => {
    if (String(window.getSelection() ?? "") !== "") return;
    $("toast").hidden = true;
  });
}

// 書き出しなどの結果を知らせる。失敗は理由の文を、成功は message(result) を出す（取り消しは何も出さない）
function report(result, message) {
  if (!result.ok) {
    if (result.reason !== "cancelled") showToast(reasonText(result.reason), [], true);
    return;
  }
  showToast(message(result), result.warnings || [], false);
}

// ---- メニュー ----

// メニューの項目。close はクリックで onClick の前に呼ぶ（メニューを閉じる関数）
function menuButton(label, disabled, onClick, close) {
  const button = document.createElement("button");
  button.type = "button";
  button.setAttribute("role", "menuitem");
  button.textContent = label;
  button.disabled = disabled;
  button.addEventListener("click", () => {
    close();
    onClick();
  });
  return button;
}

// メニューの見出し
function menuLabel(text) {
  const label = document.createElement("div");
  label.className = "menu-label";
  label.textContent = text;
  return label;
}

// ---- 起動 ----

// DOM が読めたら start を 1 回だけ呼ぶ（すでに読めていればすぐ）
function onReady(start) {
  let started = false;
  const run = () => {
    if (started) return;
    started = true;
    start();
  };
  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", run);
  } else {
    run();
  }
}
