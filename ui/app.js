// 画面の処理。Rust 側の関数は Tauri の invoke で呼ぶ（app.rs の MAIN_COMMANDS、capabilities/main.json と一致させる）。
// 書式はすべて Rust 側で作る。ここでは一覧の表示、選択、メニューだけを受け持つ。
"use strict";

// common.js の COMMON_REASONS に、この画面だけの文を足す
const REASONS = {
  ...COMMON_REASONS,
  db_missing: "rekordbox の DB が見つかりません。設定で場所を指定できます。",
  key_unresolved: "DB の鍵を自動で取得できませんでした。設定の「データベースの鍵」から入力できます。",
  key_error: "DB を開けませんでした。鍵が違う可能性があります。設定から鍵を入力できます。",
  schema_error: "DB の形式が想定と違うため読めません。",
  busy: "DB が使用中です。少し待ってから再読み込みしてください。",
  io_error: "DB を読めませんでした。",
  bad_range: "年月の指定が正しくありません。",
  stale: "一覧が古くなっています。再読み込みしてください。",
  template_missing: "HTML セトリのテンプレートが見つかりません。",
  export_failed: "書き出しに失敗しました。",
  no_selection: "曲を選んでください。",
  bad_format: "書き出しの形式が正しくありません。",
  bad_key_format: "鍵の形式が違います（16 進 64 文字）。",
  no_window: "セトリ編集・画像化のウィンドウを開けませんでした。",
};

// 鍵の取得元の表示名
const KEY_SOURCE_LABELS = {
  cache: "保存済みの鍵",
  options: "rekordbox の設定",
  url: "鍵の取得元 URL",
  manual: "手動入力",
  "plain-dev": "開発用（暗号化なし）",
};

const KEY_REASONS = new Set(["key_unresolved", "key_error"]);

const PLAYED_SOURCES = {
  settings_file: "rekordbox の設定",
  manual: "手動",
  fallback: "設定を読めないため 0 秒",
};

// 右クリックのメニュー。format は export の FORMATS の id
const MENU = [
  {
    label: "コピー",
    items: [
      { action: "copy", format: "youtube", label: "YouTube タイムスタンプ" },
      { action: "copy", format: "mixcloud_cue", label: "Mixcloud CUE" },
      { action: "copy", format: "csv", label: "CSV" },
      { action: "copy", format: "json", label: "JSON" },
    ],
  },
  {
    label: "保存…",
    items: [
      { action: "save", format: "mixcloud_cue", label: "Mixcloud CUE…" },
      { action: "save", format: "csv", label: "CSV…" },
      { action: "save", format: "json", label: "JSON…" },
      { action: "save", format: "youtube", label: "YouTube タイムスタンプ（テキスト）…" },
    ],
  },
  {
    // HTML セトリと画像は、このウィンドウで編集してから書き出す
    label: "編集・画像",
    items: [{ action: "preview", format: "html", label: "セトリ編集・画像化…" }],
  },
];

// 「この月のすべて」を選んでいるときの sessionKey の頭
const MONTH_KEY_PREFIX = "month:";

const state = {
  sessions: [],
  // 一覧に出している年月（YYYY-MM）。履歴が無ければ null
  month: null,
  // 月を選ぶカレンダーで出している年。閉じていれば null
  pickerYear: null,
  sessionKey: null,
  // 一覧の見出し
  title: "",
  tracks: [],
  selected: new Set(),
  anchor: -1,
  cursor: -1,
  // 0:00 にする曲の id。null なら選んだ範囲の最初の曲
  baseId: null,
  busy: false,
};

// ---- 時間の書式 ----

function formatOffset(seconds, withHours) {
  const sign = seconds < 0 ? "-" : "";
  const total = Math.floor(Math.abs(seconds));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const ss = String(s).padStart(2, "0");
  if (h || withHours) {
    return `${sign}${h}:${String(m).padStart(2, "0")}:${ss}`;
  }
  return `${sign}${m}:${ss}`;
}

function formatGap(seconds) {
  if (seconds === null || seconds === undefined) return "";
  return formatOffset(seconds, false);
}

// ---- 状態の表示 ----

let lastStatus = null;
// 最後に出した get_status の番号。古い応答（待っている間の確認など）は捨てる
let statusRequest = 0;

async function refreshStatus() {
  const token = ++statusRequest;
  const status = await call("get_status");
  if (token !== statusRequest) return;
  if (!status || status.ok === false) return;
  lastStatus = status;
  renderStatus();
  showSettingsNotice(status.settingsNotice);
}

// 一覧の読み込みを待つ間、状態をときどき読み直す（鍵の取得中であることを出すため）
const STATUS_POLL_MS = 500;

async function withStatusPolling(promise) {
  let polling = false;
  const timer = setInterval(() => {
    if (polling) return;
    polling = true;
    refreshStatus().finally(() => (polling = false));
  }, STATUS_POLL_MS);
  try {
    return await promise;
  } finally {
    clearInterval(timer);
  }
}

// 読み込みの時刻。表示の時刻帯で出す（名前が不正なら PC の時刻帯で出す）
function formatReadTime(ms, zone) {
  const at = new Date(ms);
  try {
    return new Intl.DateTimeFormat("ja-JP", {
      hour: "numeric",
      minute: "2-digit",
      second: "2-digit",
      hour12: false,
      timeZone: zone,
    }).format(at);
  } catch {
    return at.toLocaleTimeString("ja-JP", { hour12: false });
  }
}

let settingsNoticeShown = false;

// 設定ファイルの問題は、最初に受け取ったとき 1 回だけ知らせる
function showSettingsNotice(notice) {
  if (settingsNoticeShown || !notice) return;
  settingsNoticeShown = true;
  if (notice.kind === "recovered") {
    showToast(
      `設定ファイルが壊れていたため、既定の設定で起動しました。元のファイルは ${notice.backup} として残しています。`,
      [],
      true,
    );
  } else if (notice.kind === "unreadable") {
    showToast(
      "設定ファイルを読めなかったため、既定の設定で起動しました。設定の画面で保存するまで、設定は保存しません。",
      [],
      true,
    );
  }
}

function renderStatus() {
  const status = lastStatus;
  if (!status) return;
  const played = status.playedTime;
  const parts = [];
  if (status.source.keyResolving) parts.push("<strong>データベースの鍵を確認しています…</strong>");
  parts.push(
    `再生時間設定 <strong>${played.seconds} 秒</strong>（${escapeHtml(PLAYED_SOURCES[played.source] || "")}）`,
  );
  parts.push(`表示 ${escapeHtml(status.timeZone)}`);
  if (status.source.lastReadAt) {
    parts.push(`読み込み ${escapeHtml(formatReadTime(status.source.lastReadAt, status.timeZone))}`);
  }
  $("status").innerHTML = parts.join(" ・ ");
  renderUpdate(status.update);
}

// ---- 更新 ----

// 起動時の更新の確認とダウンロードは裏で進む。済むまで状態をときどき読み直す
const UPDATE_POLL_MS = 20000;
// 読み直すのは起動から 10 分まで（その後も、再読み込みなどで状態を読めば出る）
const UPDATE_POLL_LIMIT = 30;
let updatePolls = 0;
let updateTimer = null;
let applyingUpdate = false;

function renderUpdate(update) {
  const button = $("apply-update");
  const ready = Boolean(update && update.ready);
  if (ready && updateTimer !== null) {
    clearInterval(updateTimer);
    updateTimer = null;
  }
  if (!ready) {
    button.hidden = true;
    return;
  }
  button.textContent = `v${update.version} に更新して再起動`;
  button.disabled = applyingUpdate;
  button.hidden = false;
}

function watchUpdate() {
  updateTimer = setInterval(() => {
    updatePolls += 1;
    if (updatePolls > UPDATE_POLL_LIMIT) {
      clearInterval(updateTimer);
      updateTimer = null;
      return;
    }
    refreshStatus();
  }, UPDATE_POLL_MS);
}

// 成功したらアプリが終わり、新しい版で起動し直す。失敗は知らせない（ログに残る）
async function applyUpdate() {
  if (applyingUpdate) return;
  applyingUpdate = true;
  $("apply-update").disabled = true;
  const result = await call("apply_update");
  if (!result.ok) {
    applyingUpdate = false;
    $("apply-update").disabled = false;
  }
}

function showNotice(reason) {
  const notice = $("notice");
  if (!reason) {
    notice.hidden = true;
    return;
  }
  $("notice-text").textContent = reasonText(reason);
  $("notice-settings").hidden = !KEY_REASONS.has(reason);
  notice.hidden = false;
}

function escapeHtml(text) {
  return String(text ?? "").replace(
    /[&<>"']/g,
    (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c],
  );
}

// ---- 履歴（セッション）の一覧 ----

async function loadSessions() {
  const result = await withStatusPolling(call("list_sessions"));
  await refreshStatus();
  if (!result.ok) {
    showNotice(result.reason);
    state.sessions = [];
    renderSessions();
    return false;
  }
  showNotice(null);
  state.sessions = result.sessions;
  renderSessions();
  return true;
}

// ---- 年月 ----

// セッションの年月。日付（開始時刻の日。YYYY-MM-DD（曜））の先頭 7 文字
function monthOf(session) {
  return session.date.slice(0, 7);
}

// 履歴のある年月（新しい順。sessions が新しい順に並んでいるため）
function historyMonths() {
  return [...new Set(state.sessions.map(monthOf))].sort().reverse();
}

function shiftMonth(month, delta) {
  const [year, mon] = month.split("-").map(Number);
  const index = year * 12 + (mon - 1) + delta;
  return `${Math.floor(index / 12)}-${String((index % 12) + 1).padStart(2, "0")}`;
}

function monthText(month) {
  const [year, mon] = month.split("-").map(Number);
  return `${year}年${mon}月`;
}

// 年月を変える（状態を移すのはここだけ）。一覧の曲はそのままにする
function setMonth(month) {
  state.month = month;
  state.pickerYear = null;
  renderMonthBar();
  renderSessions();
}

function stepMonth(delta) {
  const months = historyMonths();
  if (!state.month || !months.length) return;
  const next = shiftMonth(state.month, delta);
  // 履歴のある最も古い月より前と、最も新しい月より後へは動かない
  if (next < months[months.length - 1] || next > months[0]) return;
  setMonth(next);
}

function renderMonthBar() {
  const months = historyMonths();
  const label = $("month-label");
  label.textContent = state.month ? monthText(state.month) : "履歴なし";
  label.disabled = !state.month;
  label.setAttribute("aria-expanded", String(state.pickerYear !== null));
  $("month-prev").disabled = !state.month || state.month <= months[months.length - 1];
  $("month-next").disabled = !state.month || state.month >= months[0];
  renderMonthPicker();
}

// 月を選ぶカレンダー。履歴のある月だけ押せる
function renderMonthPicker() {
  const picker = $("month-picker");
  if (state.pickerYear === null) {
    picker.hidden = true;
    return;
  }
  const months = new Set(historyMonths());
  const years = [...months].map((m) => Number(m.slice(0, 4)));
  const year = state.pickerYear;
  $("year-label").textContent = `${year}年`;
  $("year-prev").disabled = year <= Math.min(...years);
  $("year-next").disabled = year >= Math.max(...years);
  const grid = $("month-grid");
  grid.textContent = "";
  for (let mon = 1; mon <= 12; mon++) {
    const value = `${year}-${String(mon).padStart(2, "0")}`;
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = `${mon}月`;
    button.disabled = !months.has(value);
    button.setAttribute("aria-current", String(value === state.month));
    button.addEventListener("click", () => setMonth(value));
    grid.append(button);
  }
  picker.hidden = false;
}

function openMonthPicker() {
  if (!state.month) return;
  state.pickerYear = state.pickerYear === null ? Number(state.month.slice(0, 4)) : null;
  renderMonthBar();
  if (state.pickerYear !== null) $("month-grid").querySelector('[aria-current="true"]')?.focus();
}

function stepPickerYear(delta) {
  if (state.pickerYear === null) return;
  state.pickerYear += delta;
  renderMonthPicker();
}

function closeMonthPicker() {
  if (state.pickerYear === null) return;
  state.pickerYear = null;
  renderMonthBar();
}

function sessionButton(key, dateText, countText, metaText) {
  const button = document.createElement("button");
  button.type = "button";
  button.dataset.key = key;
  button.setAttribute("aria-current", String(key === state.sessionKey));
  const date = document.createElement("span");
  date.className = "session-date";
  date.textContent = dateText;
  const count = document.createElement("span");
  count.className = "session-count";
  count.textContent = countText;
  const meta = document.createElement("span");
  meta.className = "session-meta";
  meta.textContent = metaText;
  button.append(date, count, meta);
  return button;
}

function renderSessions() {
  const list = $("session-list");
  list.textContent = "";
  const empty = (text) => {
    const item = document.createElement("li");
    item.className = "session-empty";
    item.textContent = text;
    list.append(item);
  };
  if (state.sessions.length === 0) {
    empty("履歴がありません。");
    return;
  }
  const sessions = state.sessions.filter((s) => monthOf(s) === state.month);
  if (sessions.length === 0) {
    empty("この月の履歴はありません。");
    return;
  }
  // 先頭は月のすべての曲（日をまたいだセットなどをまとめて選ぶため）
  const total = sessions.reduce((sum, s) => sum + s.count, 0);
  const all = document.createElement("li");
  const allButton = sessionButton(
    MONTH_KEY_PREFIX + state.month,
    "この月のすべて",
    `${total} 曲`,
    `${sessions.length} 回の履歴`,
  );
  allButton.classList.add("session-all");
  allButton.addEventListener("click", () => openMonth(state.month));
  all.append(allButton);
  list.append(all);
  for (const session of sessions) {
    const item = document.createElement("li");
    const button = sessionButton(
      session.key,
      session.date,
      `${session.count} 曲`,
      `${session.timeRange} ・ ${session.label}`,
    );
    button.addEventListener("click", () => openSession(session.key));
    item.append(button);
    list.append(item);
  }
}

function sessionTitle(key) {
  const session = state.sessions.find((s) => s.key === key);
  return session ? `${session.date} ${session.timeRange} ・ ${session.label}` : "";
}

async function openSession(key) {
  state.sessionKey = key;
  renderSessions();
  await loadTracks({ kind: "session", key }, sessionTitle(key));
}

// 月のすべての曲（開始時刻がその月の曲）を出す
async function openMonth(month) {
  state.sessionKey = MONTH_KEY_PREFIX + month;
  renderSessions();
  await loadTracks({ kind: "month", month }, `${monthText(month)}のすべて`);
}

// ---- 曲の一覧 ----

let lastQuery = null;
// 最後に出した list_tracks の番号。古い要求の応答は捨てる（preview.js の load と同じ考え方）
let tracksRequest = 0;

async function loadTracks(query, title) {
  lastQuery = { query, title };
  const token = ++tracksRequest;
  const result = await withStatusPolling(call("list_tracks", query));
  if (token !== tracksRequest) return;
  await refreshStatus();
  if (token !== tracksRequest) return;
  if (!result.ok) {
    showToast(reasonText(result.reason), [], true);
    if (!(result.reason in { bad_range: 1, bad_request: 1 })) showNotice(result.reason);
    return;
  }
  showNotice(null);
  const keepSelection = state.title === title;
  const previous = keepSelection ? new Set(state.selected) : new Set();
  state.title = title;
  state.tracks = result.tracks;
  const ids = new Set(state.tracks.map((t) => t.id));
  state.selected = new Set([...previous].filter((id) => ids.has(id)));
  if (!ids.has(state.baseId)) state.baseId = null;
  if (state.cursor >= state.tracks.length || !keepSelection) state.cursor = -1;
  if (!keepSelection) state.anchor = -1;
  renderTracks();
}

function baseIndex() {
  // 0:00 にする曲：指定があればそれ、なければ選択の最初、なければ一覧の最初
  if (state.baseId) {
    const index = state.tracks.findIndex((t) => t.id === state.baseId);
    if (index >= 0) return index;
  }
  const first = state.tracks.findIndex((t) => state.selected.has(t.id));
  return first >= 0 ? first : 0;
}

// この秒数以上空いた曲の上に、太い線を引く
const LONG_GAP_SEC = 600;

// 基準の曲（0:00）からの経過時間の書式。最後の曲が 1 時間を超えるなら時も出す
function offsetFormatter(base) {
  const baseStart = base >= 0 ? state.tracks[base].startMs : 0;
  const lastOffset = state.tracks.length
    ? (state.tracks[state.tracks.length - 1].startMs - baseStart) / 1000
    : 0;
  const withHours = lastOffset >= 3600;
  return (track) => formatOffset((track.startMs - baseStart) / 1000, withHours);
}

function renderTracks() {
  $("tracks-title").textContent = state.title || "履歴を選んでください";
  const body = $("track-body");
  body.textContent = "";
  const base = state.tracks.length ? baseIndex() : -1;
  const offsetText = offsetFormatter(base);
  const fragment = document.createDocumentFragment();
  state.tracks.forEach((track, index) => {
    const row = document.createElement("tr");
    row.dataset.index = String(index);
    row.setAttribute("aria-selected", String(state.selected.has(track.id)));
    if (index === base) row.classList.add("base");
    if (index === state.cursor) row.classList.add("cursor");
    const cells = [
      ["num", String(index + 1)],
      ["time offset", offsetText(track)],
      ["time", track.clock],
      ["time gap", formatGap(track.gapSec)],
      ["title", track.title],
      ["artist", track.artist ?? ""],
      ["num", track.bpm ? track.bpm.toFixed(2) : ""],
      ["key", track.key ?? ""],
    ];
    for (const [cls, text] of cells) {
      const cell = document.createElement("td");
      cell.className = cls;
      cell.textContent = text;
      if (cls === "title" || cls === "artist") cell.title = text;
      row.append(cell);
    }
    fragment.append(row);
    const gapCell = row.children[3];
    if (track.gapSec !== null && track.gapSec < 60) {
      gapCell.classList.add("short");
      gapCell.title = "前の曲から 60 秒未満です（読み込み直しや、すぐ切り替えた曲の可能性があります）";
    }
    // 前の曲から 10 分以上空いたら、行の上の線を太くしてセットの切れ目を見せる
    if (track.gapSec !== null && track.gapSec >= LONG_GAP_SEC) {
      row.classList.add("break");
      gapCell.title = "前の曲から 10 分以上空いています（別のセットの始まりの可能性があります）";
    }
    if (track.spotify || track.unknown) row.children[4].classList.add("dim");
  });
  body.append(fragment);
  renderSelectionInfo();
}

function renderSelectionInfo() {
  const count = state.selected.size;
  const total = state.tracks.length;
  $("selection-info").textContent = total ? `${count} / ${total} 曲を選択中` : "";
}

function updateRowStates() {
  const body = $("track-body");
  const base = state.tracks.length ? baseIndex() : -1;
  const baseChanged = body.querySelector("tr.base")?.dataset.index !== String(base);
  // 基準の曲が変わったら、表は作り直さず経過の列の文字だけ書き換える
  const offsetText = baseChanged ? offsetFormatter(base) : null;
  for (const row of body.rows) {
    const index = Number(row.dataset.index);
    const track = state.tracks[index];
    row.setAttribute("aria-selected", String(state.selected.has(track.id)));
    row.classList.toggle("cursor", index === state.cursor);
    if (offsetText) {
      row.classList.toggle("base", index === base);
      row.cells[1].textContent = offsetText(track);
    }
  }
  renderSelectionInfo();
}

// ---- 選択 ----

function selectRange(from, to, additive) {
  if (!additive) state.selected.clear();
  const [a, b] = from <= to ? [from, to] : [to, from];
  for (let i = a; i <= b; i++) state.selected.add(state.tracks[i].id);
}

function clickRow(index, event) {
  const id = state.tracks[index].id;
  if (event.shiftKey && state.anchor >= 0) {
    selectRange(state.anchor, index, event.ctrlKey);
  } else if (event.ctrlKey) {
    if (state.selected.has(id)) state.selected.delete(id);
    else state.selected.add(id);
    state.anchor = index;
  } else {
    state.selected = new Set([id]);
    state.anchor = index;
  }
  state.cursor = index;
  updateRowStates();
}

function selectAll() {
  state.selected = new Set(state.tracks.map((t) => t.id));
  updateRowStates();
}

function moveCursor(delta, extend) {
  if (!state.tracks.length) return;
  const next = Math.max(0, Math.min(state.tracks.length - 1, (state.cursor < 0 ? -1 : state.cursor) + delta));
  if (extend) {
    if (state.anchor < 0) state.anchor = state.cursor < 0 ? next : state.cursor;
    selectRange(state.anchor, next, false);
  } else {
    state.selected = new Set([state.tracks[next].id]);
    state.anchor = next;
  }
  state.cursor = next;
  updateRowStates();
  $("track-body").rows[next]?.scrollIntoView({ block: "nearest" });
}

function selectedIds() {
  return state.tracks.filter((t) => state.selected.has(t.id)).map((t) => t.id);
}

// ---- 右クリックのメニュー ----

let menuTarget = -1;

function openMenu(x, y, rowIndex) {
  menuTarget = rowIndex;
  const menu = $("menu");
  menu.textContent = "";
  const count = state.selected.size;
  const head = document.createElement("div");
  head.className = "menu-label";
  head.textContent = count ? `${count} 曲を書き出す` : "曲を選んでください";
  menu.append(head);
  for (const group of MENU) {
    const sep = document.createElement("div");
    sep.className = "menu-sep";
    const label = document.createElement("div");
    label.className = "menu-label";
    label.textContent = group.label;
    menu.append(sep, label);
    for (const item of group.items) {
      menu.append(menuButton(item.label, count === 0, () => runExport(item.action, item.format)));
    }
  }
  const sep = document.createElement("div");
  sep.className = "menu-sep";
  menu.append(sep);
  menu.append(
    menuButton("この曲を 0:00 にする", rowIndex < 0, () => {
      state.baseId = state.tracks[rowIndex].id;
      renderTracks();
    }),
  );
  menu.append(
    menuButton("0:00 の指定を解除", state.baseId === null, () => {
      state.baseId = null;
      renderTracks();
    }),
  );
  menu.hidden = false;
  // 画面からはみ出さない位置に置く
  const rect = menu.getBoundingClientRect();
  const left = Math.min(x, window.innerWidth - rect.width - 4);
  const top = Math.min(y, window.innerHeight - rect.height - 4);
  menu.style.left = `${Math.max(4, left)}px`;
  menu.style.top = `${Math.max(4, top)}px`;
  menu.querySelector("button:not(:disabled)")?.focus();
}

function menuButton(label, disabled, onClick) {
  const button = document.createElement("button");
  button.type = "button";
  button.setAttribute("role", "menuitem");
  button.textContent = label;
  button.disabled = disabled;
  button.addEventListener("click", () => {
    closeMenu();
    onClick();
  });
  return button;
}

function closeMenu() {
  const menu = $("menu");
  if (menu.hidden) return;
  menu.hidden = true;
  $("track-body").focus();
}

function menuKey(event) {
  const buttons = [...$("menu").querySelectorAll("button:not(:disabled)")];
  const index = buttons.indexOf(document.activeElement);
  if (event.key === "ArrowDown") {
    buttons[(index + 1) % buttons.length]?.focus();
  } else if (event.key === "ArrowUp") {
    buttons[(index - 1 + buttons.length) % buttons.length]?.focus();
  } else if (event.key === "Escape") {
    closeMenu();
  } else {
    return;
  }
  event.preventDefault();
}

// ---- 書き出し ----

// 結果の表示に使う名前。コピーの項目の名前を優先する
const FORMAT_LABELS = {};
for (const item of MENU.flatMap((g) => g.items).filter((i) => i.action !== "preview")) {
  FORMAT_LABELS[item.format] ??= item.label.replace(/…$/, "");
}

// JSON の書き出しで前に入れた DJ 名（起動中だけ覚える）。null ならまだ入れていない
let lastDjName = null;

// JSON の書き出しの前に DJ 名を尋ねる。やめたら null を返す。設定は書き換えない
async function askDjName() {
  let initial = lastDjName;
  if (initial === null) {
    // まだ入れていなければ設定の DJ 名
    const data = await call("get_settings");
    initial = (data && data.ok !== false && data.settings && data.settings.djName) || "";
  }
  const dialog = $("dj-dialog");
  const input = $("dj-dialog-name");
  input.value = initial;
  dialog.returnValue = "";
  const closed = new Promise((resolve) => dialog.addEventListener("close", resolve, { once: true }));
  dialog.showModal();
  input.focus();
  input.select();
  await closed;
  // Enter と「書き出す」は returnValue が export。Esc と「キャンセル」は空のまま
  if (dialog.returnValue !== "export") return null;
  lastDjName = input.value;
  return input.value;
}

async function runExport(action, format) {
  if (state.busy) return;
  const ids = selectedIds();
  if (!ids.length) {
    showToast(reasonText("no_selection"), [], true);
    return;
  }
  const base = state.tracks[baseIndex()];
  const options = { baseId: state.selected.has(base.id) ? base.id : null };
  if (format === "json" && action !== "preview") {
    state.busy = true;
    let djName;
    try {
      djName = await askDjName();
    } finally {
      state.busy = false;
    }
    if (djName === null) return;
    options.djName = djName;
  }
  state.busy = true;
  try {
    if (action === "preview") {
      // セトリ画像は別ウィンドウで、テンプレートと列を選んでから書き出す
      const opened = await call("open_preview", ids, options);
      if (!opened.ok) showToast(reasonText(opened.reason), [], true);
      return;
    }
    const result = await call(action === "copy" ? "copy_export" : "save_export", format, ids, options);
    if (!result.ok) {
      if (result.reason !== "cancelled") showToast(reasonText(result.reason), [], true);
      return;
    }
    const label = FORMAT_LABELS[format] || format;
    const message =
      action === "copy"
        ? `${label}を ${result.count} 曲分コピーしました。`
        : `${label}を ${result.count} 曲分保存しました：${result.path}`;
    showToast(message, result.warnings || [], false);
  } finally {
    state.busy = false;
  }
}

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
  // 警告があるときは読む時間を長くとる。クリックでも閉じる
  toastTimer = setTimeout(() => (toast.hidden = true), warnings.length || isError ? 12000 : 4000);
}

// ---- 設定 ----

async function openSettings() {
  const data = await call("get_settings");
  if (!data || data.ok === false) {
    showToast(reasonText(data && data.reason), [], true);
    return;
  }
  const s = data.settings;
  const manual = s.playedTimeOverride !== null;
  for (const radio of document.querySelectorAll('input[name="played-mode"]')) {
    radio.checked = radio.value === (manual ? "manual" : "file");
  }
  $("played-file-label").textContent =
    data.filePlayedTime === null
      ? "rekordbox の設定を使う（読めません）"
      : `rekordbox の設定を使う（現在 ${data.filePlayedTime} 秒）`;
  $("played-manual").value = manual ? String(s.playedTimeOverride) : String(data.filePlayedTime ?? 15);
  $("time-zone").value = s.displayTimeZone;
  $("dj-name").value = s.djName ?? "";
  for (const radio of document.querySelectorAll('input[name="key-notation"]')) {
    radio.checked = radio.value === s.keyNotation;
  }
  $("db-path").value = s.dbPathOverride ?? "";
  $("db-path").placeholder = data.dbPath ?? "";
  $("key-sources").value = s.keySources.join("\n");
  $("settings-error").hidden = true;
  await renderKeyState();
  $("settings-dialog").showModal();
}

// 鍵の状態。値そのものは画面に出さず、読み戻す API もない
async function renderKeyState() {
  await refreshStatus();
  const status = lastStatus;
  if (!status) return;
  const source = status.source.keySource;
  $("key-source").textContent = source ? KEY_SOURCE_LABELS[source] || source : "未取得";
  $("key-stored").textContent = status.key.stored ? "暗号化して保存済み" : "保存なし";
  $("key-no-encryption").hidden = status.key.encryptionAvailable;
  // 自動で取得できなかったときだけ手入力を出す（Now Playing と同じ）
  $("manual-key").hidden = !KEY_REASONS.has(status.source.lastError);
}

async function submitManualKey() {
  const input = $("key-input");
  const key = input.value;
  input.value = "";
  if (!key) return;
  const result = await call("submit_key", key);
  if (!result.ok) {
    $("key-hint").textContent = reasonText(result.reason);
    return;
  }
  $("key-hint").textContent = "検証しています。開けなかった場合は、この表示が残ります。";
  const ok = await loadSessions();
  await renderKeyState();
  if (ok) {
    $("key-hint").textContent = "自動で取得できなかったときだけ必要です。";
    await reload();
  }
}

async function saveSettings(event) {
  event.preventDefault();
  const manual = document.querySelector('input[name="played-mode"]:checked')?.value === "manual";
  const seconds = Number($("played-manual").value);
  if (manual && !(Number.isInteger(seconds) && seconds >= 0 && seconds <= 9999)) {
    $("settings-error").textContent = "秒数は 0〜9999 の整数で入力してください。";
    $("settings-error").hidden = false;
    return;
  }
  const keySources = $("key-sources")
    .value.split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line !== "");
  // Rust 側（settings.rs の is_https_url）は https でない行を捨てる。保存の後にそのことを知らせる
  const dropped = keySources.filter((line) => !isHttpsUrl(line)).length;
  const result = await call("set_settings", {
    playedTimeOverride: manual ? seconds : null,
    displayTimeZone: $("time-zone").value.trim(),
    djName: $("dj-name").value.trim(),
    keyNotation: document.querySelector('input[name="key-notation"]:checked')?.value ?? "alphanumeric",
    dbPathOverride: $("db-path").value.trim() || null,
    keySources,
  });
  if (!result.ok) {
    $("settings-error").textContent = reasonText(result.reason);
    $("settings-error").hidden = false;
    return;
  }
  const notes = [];
  if (result.settings.displayTimeZone !== $("time-zone").value.trim()) {
    notes.push("時刻帯の名前が分からないため、変更しませんでした。");
  }
  if (dropped > 0) {
    notes.push(`https でない URL は使えないため、${dropped} 行を除きました。`);
  }
  if (notes.length) showToast(notes[0], notes.slice(1), true);
  $("settings-dialog").close();
  await reload();
}

// settings.rs の is_https_url と同じ考え方：先頭が https://（大文字小文字は問わない）で、
// その後ろが空でなく空白を含まない
function isHttpsUrl(text) {
  return /^https:\/\/\S+$/i.test(text);
}

// ---- 読み込み ----

async function reload() {
  const ok = await loadSessions();
  if (!ok) {
    setMonth(null);
    return;
  }
  // 年月は、履歴のある月を出していればそのまま、なければ最新の履歴の月にする
  const months = historyMonths();
  if (!months.includes(state.month)) {
    const current = state.sessions.find((s) => s.key === state.sessionKey);
    setMonth(current ? monthOf(current) : (months[0] ?? null));
  } else {
    renderMonthBar();
  }
  if (lastQuery && lastQuery.query.kind === "month") {
    await openMonth(lastQuery.query.month);
    return;
  }
  const key =
    state.sessions.find((s) => s.key === state.sessionKey)?.key ?? state.sessions[0]?.key ?? null;
  if (key) {
    state.sessionKey = key;
    const session = state.sessions.find((s) => s.key === key);
    if (session && monthOf(session) !== state.month) setMonth(monthOf(session));
    renderSessions();
    await loadTracks({ kind: "session", key }, sessionTitle(key));
  }
}

function isTyping(target) {
  return (
    target instanceof HTMLInputElement ||
    target instanceof HTMLSelectElement ||
    target instanceof HTMLTextAreaElement
  );
}

function bindEvents() {
  const body = $("track-body");
  body.addEventListener("mousedown", (event) => {
    const row = event.target.closest("tr");
    if (!row || event.button !== 0) return;
    clickRow(Number(row.dataset.index), event);
  });
  body.addEventListener("contextmenu", (event) => {
    event.preventDefault();
    const row = event.target.closest("tr");
    const index = row ? Number(row.dataset.index) : -1;
    // 選んでいない行を右クリックしたら、その行だけを選ぶ
    if (index >= 0 && !state.selected.has(state.tracks[index].id)) {
      state.selected = new Set([state.tracks[index].id]);
      state.anchor = index;
    }
    if (index >= 0) state.cursor = index;
    updateRowStates();
    openMenu(event.clientX, event.clientY, index);
  });
  body.addEventListener("keydown", (event) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      moveCursor(event.key === "ArrowDown" ? 1 : -1, event.shiftKey);
      event.preventDefault();
    } else if (event.key === "ContextMenu" || (event.key === "F10" && event.shiftKey)) {
      const row = body.rows[state.cursor >= 0 ? state.cursor : 0];
      const rect = row ? row.getBoundingClientRect() : body.getBoundingClientRect();
      openMenu(rect.left + 40, rect.bottom, state.cursor);
      event.preventDefault();
    }
  });
  // 一覧以外での右クリックは WebView の既定のメニューを出さない
  document.addEventListener("contextmenu", (event) => {
    if (!isTyping(event.target)) event.preventDefault();
  });
  document.addEventListener("mousedown", (event) => {
    if (!$("menu").contains(event.target)) closeMenu();
    const insidePicker = $("month-picker").contains(event.target) || $("month-label").contains(event.target);
    if (!insidePicker) closeMonthPicker();
  });
  $("menu").addEventListener("keydown", menuKey);
  window.addEventListener("blur", () => {
    closeMenu();
    closeMonthPicker();
  });
  window.addEventListener("resize", closeMenu);
  document.addEventListener("keydown", (event) => {
    if (event.key === "F5") {
      event.preventDefault();
      reload();
    } else if (event.key.toLowerCase() === "a" && event.ctrlKey && !isTyping(event.target)) {
      event.preventDefault();
      selectAll();
    } else if (event.key === "Escape" && state.pickerYear !== null) {
      closeMonthPicker();
      $("month-label").focus();
    } else if (event.key === "Escape" && $("menu").hidden && !isTyping(event.target)) {
      state.selected.clear();
      updateRowStates();
    }
  });
  $("toast").addEventListener("click", () => ($("toast").hidden = true));
  $("reload").addEventListener("click", reload);
  $("apply-update").addEventListener("click", applyUpdate);
  $("open-settings").addEventListener("click", openSettings);
  $("settings-form").addEventListener("submit", saveSettings);
  $("settings-cancel").addEventListener("click", () => $("settings-dialog").close());
  $("dj-cancel").addEventListener("click", () => $("dj-dialog").close());
  $("played-manual").addEventListener("focus", () => {
    const manual = document.querySelector('input[name="played-mode"][value="manual"]');
    if (manual) manual.checked = true;
  });
  $("month-prev").addEventListener("click", () => stepMonth(-1));
  $("month-next").addEventListener("click", () => stepMonth(1));
  $("month-label").addEventListener("click", openMonthPicker);
  $("year-prev").addEventListener("click", () => stepPickerYear(-1));
  $("year-next").addEventListener("click", () => stepPickerYear(1));
  $("key-submit").addEventListener("click", submitManualKey);
  $("key-input").addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      submitManualKey();
    }
  });
  $("notice-settings").addEventListener("click", openSettings);
}

let started = false;

// PC の時刻帯が候補の一覧に無ければ先頭に足す
function addSystemZone() {
  let name = "";
  try {
    name = Intl.DateTimeFormat().resolvedOptions().timeZone || "";
  } catch (err) {
    return;
  }
  const list = $("zones");
  if (!name || !list) return;
  if (Array.from(list.options).some((o) => o.value === name)) return;
  const option = document.createElement("option");
  option.value = name;
  list.insertBefore(option, list.firstChild);
}

function start() {
  if (started) return;
  started = true;
  addSystemZone();
  bindEvents();
  reload();
  watchUpdate();
}

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", start);
} else {
  start();
}
