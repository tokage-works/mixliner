// メイン画面（app.js）とセトリ編集・画像化（preview.js）で共通の処理。各画面の HTML で、その画面の JS より前に読む。
// 次のものは各画面の JS で定義し、呼ばれたときに参照する：
// - REASONS（reasonText が使う。COMMON_REASONS を展開して、その画面だけの項目を足す）
"use strict";

// 両方の画面で同じ文を出す reason。同じ reason でも画面ごとに文が違うものは各画面の REASONS に置く
const COMMON_REASONS = {
  bad_request: "要求が正しくありません。",
  no_history: "履歴が見つかりません。設定で rekordbox の場所を指定するか、「ファイル」からデータを取り込めます。",
  history_unreadable: "履歴ファイルを読めませんでした。少し待ってから F5 を押してください。",
  history_missing: "履歴ファイルが見つかりません。保存先を確認して F5 を押してください。",
  serato_missing: "Serato の履歴が見つかりません。",
  db_unreadable: "データベースを読めませんでした。DJ ソフトの更新中か、ファイルのアクセス権を確認してください。",
  clipboard: "クリップボードに書き込めませんでした。",
  share_failed: "投稿画面を開けませんでした。既定のブラウザを確認してください。",
  share_too_long: "投稿文が長すぎます。本文を短くしてください。",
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

// task を同時に 1 つだけ動かす関数を作る。動いている間に頼まれた分は、最後の 1 つだけを続けて動かす
// （キーを押し続けたときなどに、もう見ない分まで順に読んで待たせないため）。
// 追い越された分は動かさず、undefined で終える
function newestOnly(task) {
  let running = false;
  let waiting = null;
  const start = async (args) => {
    running = true;
    try {
      return await task(...args);
    } finally {
      running = false;
      const next = waiting;
      waiting = null;
      if (next) next.resolve(start(next.args));
    }
  };
  return (...args) => {
    if (!running) return start(args);
    if (waiting) waiting.resolve();
    return new Promise((resolve) => (waiting = { args, resolve }));
  };
}

// ボタンを押せる・押せないにする。states は [id, 押せないか] の並び。
// 押せなくしたボタンにフォーカスがあったら、fallback（id）へ移す（どこにも無くならないように）。
// Enter を押し続けていても別の操作が始まらないよう、fallback は押しても何も起きないものにする
function setDisabled(states, fallback) {
  const focused = document.activeElement;
  for (const [id, disabled] of states) $(id).disabled = disabled;
  if (states.some(([id, disabled]) => disabled && $(id) === focused)) $(fallback).focus({ preventScroll: true });
}

function reasonText(reason) {
  return REASONS[reason] || REASONS.internal;
}

// ---- ブラウザの既定の動き ----

// IME で変換中のキー入力か（変換の確定の Enter や取り消しの Esc を、画面の操作と取り違えないため）
function isImeKey(event) {
  return event.isComposing || event.keyCode === 229;
}

// 文字を打つ欄か（選ぶ欄、チェックボックス、ラジオボタンは含まない）
function isTextField(target) {
  return (
    target instanceof HTMLTextAreaElement ||
    (target instanceof HTMLInputElement && target.type !== "checkbox" && target.type !== "radio")
  );
}

// ブラウザの機能（検索、再読み込み、カーソルブラウズ、印刷、保存、拡大、戻る・進むなど）を呼ぶキーか
const BROWSER_KEYS = new Set(["F3", "F5", "F7", "BrowserBack", "BrowserForward", "BrowserRefresh"]);
const BROWSER_CTRL_KEYS = new Set([..."fghjoprsu+-=0"]);
function isBrowserKey(event) {
  if (BROWSER_KEYS.has(event.key)) return true;
  if (event.altKey) return !event.ctrlKey && (event.key === "ArrowLeft" || event.key === "ArrowRight");
  return event.ctrlKey && BROWSER_CTRL_KEYS.has(event.key.toLowerCase());
}

// 文字を選べる所（styles.css の user-select: text と同じ）
const SELECTABLE = "input, textarea, .toast, .about-build";

// WebView の既定の動き（右クリックのメニュー、ブラウザのキー、文字の選択、戻る・進む、自動スクロール、拡大、ドラッグ）を止める。
// 起動時に、ほかのイベントを受け始める前に 1 回呼ぶ。伝わるのは止めないので、画面ごとの F5 や右クリックの処理はそのまま動く
function guardBrowserBehavior() {
  // 右クリックのメニューとブラウザのキーは、ネイティブ側（host.rs の harden）でも止めている。
  // 子ウィンドウでは、その設定が最初の読み込みに間に合わないことがあるので、ここでも止める
  window.addEventListener("contextmenu", (event) => event.preventDefault(), true);
  window.addEventListener(
    "keydown",
    (event) => {
      // Ctrl+A で画面の文字や見本の枠が青く反転しないようにする
      const selectsAll = event.ctrlKey && !event.altKey && event.key.toLowerCase() === "a";
      if (isBrowserKey(event) || (selectsAll && !isTextField(event.target))) event.preventDefault();
    },
    true,
  );
  // 選んだ文字の反転は、ほかの所を押したら消す（選べない所を押しても、WebView は消さない）
  window.addEventListener(
    "mousedown",
    (event) => {
      const selection = window.getSelection();
      if (!selection || selection.isCollapsed) return;
      if (event.target.closest?.(SELECTABLE) || isTextField(document.activeElement)) return;
      selection.removeAllRanges();
    },
    true,
  );
  // 変換中の Esc（変換の取り消し）で、開いているダイアログ（<dialog>）が閉じないようにする。
  // 変換の終わりと Esc の順は WebView で違うことがあるので、変換中か、直前のキーが変換中のものか、変換が終わった直後かを見る
  let composing = false;
  let composeEnded = 0;
  let imeKey = false;
  window.addEventListener("compositionstart", () => (composing = true), true);
  window.addEventListener("compositionend", () => {
    composing = false;
    composeEnded = performance.now();
  }, true);
  window.addEventListener("keydown", (event) => (imeKey = isImeKey(event)), true);
  document.addEventListener(
    "cancel",
    (event) => {
      if (!(event.target instanceof HTMLDialogElement)) return;
      if (composing || imeKey || performance.now() - composeEnded < 100) event.preventDefault();
    },
    true,
  );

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
    if (!isTextField(event.target)) event.preventDefault();
  });
  // 落とせるのは、入力欄への文字だけ。ファイルなどは禁止の印にする（落としたファイルを開きに行かないように）
  for (const type of ["dragover", "drop"]) {
    window.addEventListener(type, (event) => {
      const files = event.dataTransfer?.types.includes("Files");
      if (!files && isTextField(event.target)) return;
      event.preventDefault();
      if (type === "dragover" && event.dataTransfer) event.dataTransfer.dropEffect = "none";
    });
  }
}

// ---- トースト ----

let toastTimer = 0;
// 出しているトーストを消すまでの時間
let toastMs = 0;
// クリックで閉じるまでの待ち（bindToast）
let toastClosing = 0;
// この間に続けて押されたら、ダブルクリックとみなす
const DOUBLE_CLICK_MS = 500;

// トーストに箇条書きで出す警告の数
const TOAST_WARNING_LIMIT = 10;

function showToast(message, warnings, isError) {
  const toast = $("toast");
  clearTimeout(toastClosing);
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
  // 警告があるときは読む時間を長くとる。クリックでも閉じる（bindToast）
  toastMs = warnings.length || isError ? 12000 : 4000;
  startToastTimer();
}

function startToastTimer() {
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => ($("toast").hidden = true), toastMs);
}

// トーストをクリックで閉じる。文字を選んだとき（写すため）は閉じない。ダブルクリックでも選べるよう、少し待ってから閉じる
// （すぐ閉じると、2 回目の押下が下の一覧や入力欄に当たる）。閉じたら、押す前の所へフォーカスを戻す。
// マウスを置いている間は消さない（読んだり写したりしている途中で消えないように）。起動時に 1 回呼ぶ
function bindToast() {
  const toast = $("toast");
  let back = null;
  toast.addEventListener("mouseenter", () => clearTimeout(toastTimer));
  toast.addEventListener("mouseleave", startToastTimer);
  toast.addEventListener("mousedown", () => {
    clearTimeout(toastClosing);
    if (document.activeElement !== document.body) back = document.activeElement;
  });
  toast.addEventListener("click", () => {
    clearTimeout(toastClosing);
    toastClosing = setTimeout(() => {
      if (String(window.getSelection() ?? "") !== "") return;
      toast.hidden = true;
      if (document.activeElement === document.body) back?.focus({ preventScroll: true });
    }, DOUBLE_CLICK_MS);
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

// マウスが本当に動いたか。項目を描き直したときなど、止まっているマウスにも動きのイベントが来るので、
// それで光らせる項目を変えると、キーで動かした位置が引き戻される
function isRealMove(event) {
  return event.movementX !== 0 || event.movementY !== 0;
}

// メニューの項目。光らせるのはフォーカスのある 1 つだけで、マウスを動かすとそこへ移る。close はクリックで onClick の前に呼ぶ（メニューを閉じる関数）。
// shortcut は右端に出すキーの名前（省略できる）
function menuButton(label, disabled, onClick, close, shortcut) {
  const button = document.createElement("button");
  button.type = "button";
  button.setAttribute("role", "menuitem");
  button.textContent = label;
  if (shortcut) {
    const key = document.createElement("span");
    key.className = "menu-shortcut";
    key.textContent = shortcut;
    button.append(key);
  }
  button.disabled = disabled;
  button.addEventListener("click", () => {
    close();
    onClick();
  });
  button.addEventListener("mousemove", (event) => {
    if (isRealMove(event)) button.focus({ preventScroll: true });
  });
  return button;
}

// 開いたメニューにフォーカスを移す。キーで開いたときは最初の項目、マウスで開いたときは枠（どの項目も光らせない）
function focusMenu(menu, byKeyboard) {
  const first = byKeyboard ? menu.querySelector("button:not(:disabled)") : null;
  (first ?? menu).focus({ preventScroll: true });
}

// メニューを使っている間のキー。↑ ↓、Home、End で移り、Esc と Tab で閉じる。Enter と Space は項目のボタンに任せる。
// ほかのキーも後ろの一覧へは渡さない（Esc で選択まで外れる、などを防ぐ）
function menuListKey(event, menu, close) {
  if (event.altKey) return;
  event.stopPropagation();
  const buttons = [...menu.querySelectorAll("button:not(:disabled)")];
  const index = buttons.indexOf(document.activeElement);
  const last = buttons.length - 1;
  const target = {
    ArrowDown: index >= last ? 0 : index + 1,
    ArrowUp: index <= 0 ? last : index - 1,
    Home: 0,
    End: last,
  }[event.key];
  if (target !== undefined) {
    buttons[target]?.focus();
  } else if (event.key === "Escape" || event.key === "Tab") {
    close();
  } else {
    return;
  }
  event.preventDefault();
}

// ---- ダイアログ ----

// <dialog> を開き、閉じるまで待つ。押したボタンの value を返す（Esc とキャンセルは空）。first は最初にフォーカスを置く要素
async function askDialog(dialog, first) {
  dialog.returnValue = "";
  const closed = new Promise((resolve) => dialog.addEventListener("close", resolve, { once: true }));
  dialog.showModal();
  first.focus();
  await closed;
  return dialog.returnValue;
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
