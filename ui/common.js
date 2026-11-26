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
