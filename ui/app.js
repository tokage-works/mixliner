// 画面の処理。Rust 側の関数は Tauri の invoke で呼ぶ（app.rs の MAIN_COMMANDS、capabilities/main.json と一致させる）。
// 書式はすべて Rust 側で作る。ここでは一覧の表示、選択、メニューだけを受け持つ。
"use strict";

// common.js の COMMON_REASONS に、この画面だけの文を足す
const REASONS = {
  ...COMMON_REASONS,
  db_missing:
    "rekordbox の DB が見つかりません。設定で場所を指定できます。rekordbox の無い PC では、メニューの「ファイル」→「データを取り込む…」で、書き出したデータを開けます。",
  key_unresolved:
    "rekordbox のデータを開く鍵を取得できませんでした。インターネットにつないで F5 を押してください。それでも開けないときは、設定の「データベースの鍵」から入力できます。",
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
  no_tracks: "書き出す曲がありません。",
  no_window: "セトリ編集・画像化のウィンドウを開けませんでした。",
  open_failed: "ウィンドウを開けませんでした。",
  bundle_missing: "選んだフォルダに data.json がありません。書き出したフォルダ（mixliner-data_…）そのものを選んでください。",
  bundle_invalid: "data.json の形式が違うため読み込めません。",
  bundle_too_new: "新しい版で書き出したデータのため読み込めません。アプリを更新してください。",
  bundle_too_large: "data.json が大きすぎるため読み込めません。",
  bundle_unreadable: "data.json を読めませんでした。",
  library_missing: "取り込んだデータが見つかりません。",
  delete_failed: "取り込んだデータを削除できませんでした。",
  link_failed: "ブラウザを開けませんでした。",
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
// 知らせの帯に「設定を開く」を出す理由（鍵の 2 つと、DB の場所）
const SETTINGS_REASONS = new Set([...KEY_REASONS, "db_missing", "no_history"]);

const PLAYED_SOURCES = {
  settings_file: "rekordbox の設定",
  traktor_settings: "Traktor の設定",
  traktor_default: "設定を読めないため初期値を使用",
  traktor_manual: "手動",
  virtualdj_settings: "VirtualDJ の設定",
  virtualdj_default: "設定を読めないため初期値を使用",
  virtualdj_manual: "手動",
  manual: "手動",
  fallback: "設定を読めないため 0 秒",
};

// 一覧に出せる DJ ソフトの履歴。id は選ぶ欄の値で、取り込んだデータの ID（フォルダの名前）には使えない文字を付ける
const HISTORIES = [
  { id: ":rekordbox", source: "rekordbox", label: "rekordbox の履歴" },
  { id: ":serato", source: "serato", label: "Serato の履歴" },
  { id: ":virtualdj", source: "virtualdj", label: "VirtualDJ の履歴" },
  { id: ":traktor", source: "traktor", label: "Traktor の履歴" },
];

// 右クリックのメニュー。format は export の FORMATS の id。
// いちばん使う「編集・画像」を先頭に置く（決定 2026-12-20）
const MENU = [
  {
    // HTML セトリと画像は、このウィンドウで編集してから書き出す
    label: "編集・画像",
    items: [{ action: "preview", format: "html", label: "セトリ編集・画像化…" }],
  },
  {
    label: "コピー",
    items: [
      { action: "copy", format: "tracklist", label: "曲名・アーティスト・アルバム", shortcut: "Ctrl+C" },
      { action: "copy", format: "youtube", label: "YouTube タイムスタンプ" },
      { action: "copy", format: "mixcloud_cue", label: "Mixcloud CUE" },
      { action: "copy", format: "csv", label: "CSV" },
      { action: "copy", format: "json", label: "JSON" },
    ],
  },
  {
    label: "ファイルに保存",
    items: [
      { action: "save", format: "mixcloud_cue", label: "Mixcloud CUE…" },
      { action: "save", format: "csv", label: "CSV…" },
      { action: "save", format: "json", label: "JSON…" },
      { action: "save", format: "youtube", label: "YouTube タイムスタンプ（テキスト）…" },
    ],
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
  // 一覧の読み込みに使った再生時間設定。取り込んだ履歴では書き出し元の値。
  playedSec: 0,
  // 補正値の出どころ。取り込んだデータでも読み取り元の注意を出す。
  timeSource: "",
  skipped: 0,
  monthCounts: null,
  // 左の一覧の「Rewind」に付ける年（get_rewind_year）。まだ分からなければ undefined、無ければ null
  rewindYear: undefined,
  selected: new Set(),
  anchor: -1,
  cursor: -1,
  // 0:00 にする曲の id。null なら選んだ範囲の最初の曲
  baseId: null,
  busy: false,
  // 取り込んだデータの一覧（list_library の entries。取り込んだのが新しい順）
  library: [],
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
  const bundle = status.bundle;
  const parts = [];
  // データ一式を取り込んでいる間は、写したアートワークの数を出す（Dropbox のオンラインのみのファイルは遅い）
  const importing = status.importing;
  if (importing) {
    const count = importing.total ? ` 画像 ${importing.done} / ${importing.total}` : "";
    parts.push(`<strong>データを取り込んでいます…${count}</strong>`);
  }
  const rekordbox = !bundle && status.history === "rekordbox";
  if (rekordbox && status.source.keyResolving) parts.push("<strong>データベースの鍵を確認しています…</strong>");
  // 読み込んだデータは、書き出したときの再生時間設定で開始時刻を出す（この PC の設定は使わない）
  // Serato の時刻は、ずらさない
  if (played.source !== "serato_load") {
    const playedSource = bundle ? "書き出したときの値" : PLAYED_SOURCES[played.source] || "";
    parts.push(`再生時間設定 <strong>${played.seconds} 秒</strong>（${escapeHtml(playedSource)}）`);
  }
  parts.push(`表示 ${escapeHtml(status.timeZone)}`);
  const readAt = (rekordbox ? status.source : status[status.history])?.lastReadAt;
  if (!bundle && readAt) {
    parts.push(`読み込み ${escapeHtml(formatReadTime(readAt, status.timeZone))}`);
  }
  $("status").innerHTML = parts.join(" ・ ");
  renderBundleBar(bundle, status.timeZone);
  renderRewindLink();
  renderUpdate(status.update);
}

// 日時を「2026-12-06 21:05」の形にする（表示の時刻帯で）
function formatDateTime(ms, zone) {
  const options = {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  };
  let parts;
  try {
    parts = new Intl.DateTimeFormat("ja-JP", { ...options, timeZone: zone }).formatToParts(new Date(ms));
  } catch {
    parts = new Intl.DateTimeFormat("ja-JP", options).formatToParts(new Date(ms));
  }
  const get = (type) => parts.find((p) => p.type === type)?.value ?? "";
  return `${get("year")}-${get("month")}-${get("day")} ${get("hour")}:${get("minute")}`;
}

// ビルドの記号。起点（2026-01-01 UTC）からの分を 36 進の大文字 5 桁にする。
// 作業の時刻をそのまま見せないため（戻せば時刻は分かる）。桁をそろえるので、文字の順に並べると古い順になる
const BUILD_EPOCH_MS = Date.UTC(2026, 0, 1);
function buildCode(builtAt) {
  const minutes = Math.max(0, Math.floor((builtAt - BUILD_EPOCH_MS) / 60000));
  return minutes.toString(36).toUpperCase().padStart(5, "0");
}

// どのビルドが動いているかを、ヘルプの「Mixliner について」に 1 行で出す
// （「v0.5.0 · ビルド 0AB3C · 7ca7ba0」）。問い合わせのときに伝えてもらう。
// 配布用のビルド（npm run build、dist:dev、CI）でないときは build が null で「開発中のビルド」と出す
function aboutBuildText(version, build) {
  const parts = [`v${version}`];
  if (!build) {
    parts.push("開発中のビルド");
  } else {
    parts.push(`ビルド ${buildCode(build.builtAt)}`, build.commit);
    if (build.dirty) parts.push("未コミットの変更あり");
  }
  return parts.join(" · ");
}

// 制作者のリンクを既定のブラウザで開く。開く URL はアプリの側で決め、ここからは種類だけを渡す
async function openLink(event) {
  const button = event.target.closest("[data-link]");
  if (!button || !$("about-dialog").open) return;
  const result = await call("open_link", button.dataset.link);
  if (!result.ok) showToast(reasonText(result.reason), [], true);
}

// 閉じるボタンと同じ。直した内容が残っていれば、アプリの側が確かめる
function quitApp() {
  return call("quit");
}

// テンプレートの管理は別ウィンドウで開く。開けなかったときだけ知らせる
async function openTemplateManager() {
  const result = await call("open_template_manager");
  if (!result.ok) showToast(reasonText(result.reason), [], true);
}

// Rewind（1 年のまとめ）は別ウィンドウで開く。開けなかったときだけ知らせる
async function openRanking() {
  const result = await call("open_ranking");
  if (!result.ok) {
    showToast(reasonText(result.reason), [], true);
    return;
  }
  // 年末年始は、一度開いたら左の行の色を戻す
  await refreshStatus();
}

// 左の一覧の下の「Rewind」の行。年末年始（get_status の rewind.year がある間）は、その年の名前にする。
// その年の履歴が Rewind の集計対象に無ければ、開いたときに出る期間（直近 1 年）に合わせて、ふだんの名前のまま。
// 集計対象は表示中の履歴と違うことがある。答えが届くまでは、表示中の履歴で決めておく
function renderRewindLink() {
  const link = $("rewind-link");
  const rewind = lastStatus?.rewind;
  link.hidden = !rewind || state.sessions.length === 0;
  if (link.hidden) return;
  const found =
    state.rewindYear === undefined
      ? historyMonths().some((m) => Number(m.slice(0, 4)) === rewind.year)
      : state.rewindYear === rewind.year;
  const year = found ? rewind.year : null;
  $("rewind-name").textContent = year ? `Rewind ${year}` : "Rewind";
  $("rewind-meta").textContent = year ? "まとめ画像とデータ" : "直近 1 年のまとめ画像とデータ";
  link.classList.toggle("has-year", year !== null);
  link.classList.toggle("is-new", year !== null && !rewind.seen);
}

// 「Rewind」に付ける年を確かめ直す。1 年分の履歴を、ほかのソフトの分も読むことがあるので、
// 一覧を読み直しても、曲の表を読み終えるまで待つ（loadTracks）
let rewindYearStale = false;
const readRewindYear = newestOnly(() => call("get_rewind_year"));

async function refreshRewindYear() {
  rewindYearStale = false;
  if (!lastStatus?.rewind?.year) return;
  const token = sessionsRequest;
  const result = await readRewindYear();
  if (!result?.ok || token !== sessionsRequest) return;
  state.rewindYear = result.year;
  renderRewindLink();
}

async function openAbout() {
  await refreshStatus();
  if (!lastStatus) return;
  $("about-build").textContent = aboutBuildText(lastStatus.version, lastStatus.build);
  $("about-dialog").showModal();
  $("about-close").focus();
}

// 取り込んだデータを出している間だけ、上に帯を出す
function renderBundleBar(bundle, zone) {
  $("bundle-bar").hidden = !bundle;
  renderSourceSelect();
  if (!bundle) return;
  const history = HISTORIES.find(({ source }) => source === lastStatus.history);
  $("close-bundle").hidden = !lastStatus.histories.length;
  $("close-bundle").textContent = `${history.label}に戻る`;
  const details = [`${bundle.count} 曲`];
  if (bundle.exportedAtMs) details.push(`${formatDateTime(bundle.exportedAtMs, zone)} に書き出し`);
  if (bundle.djName) details.push(`DJ ${bundle.djName}`);
  $("bundle-text").textContent = `取り込んだデータを表示中：${bundle.name}（${details.join("、")}）`;
}

// 左の上の欄に今出している選択肢（名前と件数）。変わらなければ作り直さない
let sourceOptions = "";

// 左上の欄と「表示」メニューで同じ検出結果を使う。
function histories() {
  return HISTORIES.filter(({ source }) => lastStatus?.histories?.includes(source));
}

// 今出している履歴か、取り込んだデータの ID
function currentSource() {
  return lastStatus?.bundle?.id ?? `:${lastStatus?.history ?? "rekordbox"}`;
}

// 左の上の、一覧に出すデータを選ぶ欄。選んでいるものは get_status の bundle と history で決まる。
// 状態の読み直し（30 秒ごと）でも呼ばれるので、開いている欄を閉じないよう、選択肢が変わったときだけ作り直す
function renderSourceSelect() {
  const select = $("source-select");
  const current = currentSource();
  const unlisted = Boolean(lastStatus?.bundle) && !state.library.some((entry) => entry.id === current);
  const missingHistory = !lastStatus?.bundle && !histories().some(({ id }) => id === current);
  const signature = JSON.stringify([
    missingHistory ? current : null,
    histories().map((history) => history.id),
    state.library.map((entry) => [entry.id, entry.count, entry.djName]),
    unlisted ? current : "",
  ]);
  if (signature === sourceOptions) {
    if (select.value !== current) select.value = current;
    return;
  }
  sourceOptions = signature;
  const option = (value, label) => {
    const element = document.createElement("option");
    element.value = value;
    element.textContent = label;
    return element;
  };
  select.textContent = "";
  if (missingHistory) {
    const missing = option(current, "履歴が見つかりません");
    missing.disabled = true;
    select.append(missing);
  }
  select.append(...histories().map((history) => option(history.id, history.label)));
  const entries = state.library.map((entry) => {
    const details = [`${entry.count} 曲`];
    if (entry.djName) details.push(`DJ ${entry.djName}`);
    return option(entry.id, `${entry.id}（${details.join("、")}）`);
  });
  if (unlisted) entries.push(option(current, current));
  if (entries.length) {
    const group = document.createElement("optgroup");
    group.label = "取り込んだデータ";
    group.append(...entries);
    select.append(group);
  }
  select.value = current;
}

// ---- 更新 ----

// 更新の確認とダウンロードは裏で進む（起動時と、その後も定期的に。src-tauri/src/update.rs）。
// 状態をときどき読み直す。準備ができた後も、さらに新しい版に差し替わることがあるので続ける。
// get_status は軽い（DB は読まない）ので、開いている間ずっと続けてよい
const UPDATE_POLL_MS = 30000;
let applyingUpdate = false;

function renderUpdate(update) {
  const button = $("apply-update");
  const ready = Boolean(update && update.ready);
  if (!ready) {
    button.hidden = true;
    return;
  }
  button.textContent = `v${update.version} に更新して再起動`;
  button.disabled = applyingUpdate;
  button.hidden = false;
}

function watchUpdate() {
  setInterval(refreshStatus, UPDATE_POLL_MS);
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
  $("notice-settings").hidden = !SETTINGS_REASONS.has(reason);
  notice.hidden = false;
}

function escapeHtml(text) {
  return String(text ?? "").replace(
    /[&<>"']/g,
    (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c],
  );
}

// ---- 履歴（セッション）の一覧 ----

// 最後に出した list_sessions の番号。鍵の取得などで待つ間にデータを切り替えると、前の応答が後から届くので捨てる
let sessionsRequest = 0;
// 読んでいる最中の list_sessions の数。自動の読み直しは、この間は始めない
let sessionsLoading = 0;

// 読めたら true、失敗なら false。後から頼んだ読み込みに追い越されたら何も変えずに null（呼んだ側もそこで止める）。
// retryKey：手での読み直し（F5）なら、鍵が取れなかったあとの待ちの間でも、すぐ取り直させる。
// auto：自動の読み直しなら、読めなくても今の一覧を残し（null）、中身が同じなら描き直さない
async function loadSessions({ retryKey = false, auto = false } = {}) {
  const token = ++sessionsRequest;
  sessionsLoading++;
  let result;
  try {
    result = await withStatusPolling(call("list_sessions", retryKey ? { retryKey: true } : null));
  } finally {
    sessionsLoading--;
  }
  if (token !== sessionsRequest) return null;
  await refreshStatus();
  if (auto) await pointerReleased();
  if (token !== sessionsRequest) return null;
  if (auto && !result.ok && state.sessions.length) return null;
  if (result.ok) rewindYearStale = true;
  if (result.ok && state.skipped !== (result.skipped || 0)) {
    state.skipped = result.skipped || 0;
    if (state.skipped) showToast(`履歴の一部を読み取れませんでした（${state.skipped} 件）。`, [], true);
  }
  if (auto && result.ok && sameJson(result.sessions, state.sessions) && sameJson(result.monthCounts ?? null, state.monthCounts)) {
    showNotice(null);
    return true;
  }
  if (!result.ok) {
    showNotice(result.reason === "db_missing" && !lastStatus?.histories?.length ? "no_history" : result.reason);
    state.monthCounts = null;
    state.sessions = [];
    renderSessions();
    return false;
  }
  showNotice(null);
  state.monthCounts = result.monthCounts ?? null;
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
  if (state.monthCounts) return Object.keys(state.monthCounts).sort().reverse();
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
  setDisabled(
    [
      ["month-prev", !state.month || state.month <= months[months.length - 1]],
      ["month-next", !state.month || state.month >= months[0]],
    ],
    "month-bar",
  );
  renderMonthPicker();
}

// 月を選ぶカレンダー。履歴のある月だけ押せる
function renderMonthPicker() {
  const picker = $("month-picker");
  if (state.pickerYear === null) {
    // 中にあったフォーカスは、開いたボタンへ戻す
    const hadFocus = picker.contains(document.activeElement);
    picker.hidden = true;
    if (hadFocus) $("month-label").focus();
    return;
  }
  const months = new Set(historyMonths());
  const years = [...months].map((m) => Number(m.slice(0, 4)));
  const year = state.pickerYear;
  $("year-label").textContent = `${year}年`;
  setDisabled(
    [
      ["year-prev", year <= Math.min(...years)],
      ["year-next", year >= Math.max(...years)],
    ],
    "month-picker",
  );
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

// カレンダーの矢印キー。← → で前後、↑ ↓ で上下の、履歴のある月へ移る
function monthGridKey(event) {
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const step = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -4, ArrowDown: 4 }[event.key];
  if (step === undefined) return;
  event.preventDefault();
  const buttons = [...$("month-grid").children];
  let index = buttons.indexOf(event.target) + step;
  while (buttons[index]?.disabled) index += step;
  buttons[index]?.focus();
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
  button.tabIndex = -1;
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

// 左の一覧に最後に出した月と、開いている項目
let shownMonth = null;
let shownSession = null;

// 左の一覧で、Tab で入る 1 つの項目（開いている項目。無ければ先頭）へフォーカスを移す
function focusSessions() {
  $("session-list").querySelector('button[tabindex="0"]')?.focus({ preventScroll: true });
}

function renderSessions() {
  renderRewindLink();
  const list = $("session-list");
  const monthChanged = shownMonth !== state.month;
  const moved = monthChanged || shownSession !== state.sessionKey;
  shownMonth = state.month;
  shownSession = state.sessionKey;
  // 作り直すとフォーカスが外れるので、一覧の中にあったなら、開いている項目へ戻す（上下キーで続けて動かすため）
  const hadFocus = list.contains(document.activeElement);
  const scrollTop = list.scrollTop;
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
  if (sessions.length === 0 && !state.monthCounts?.[state.month]) {
    empty("この月の履歴はありません。");
    return;
  }
  // 先頭は月のすべての曲（日をまたいだセットなどをまとめて選ぶため）
  const total = state.monthCounts?.[state.month] ?? sessions.reduce((sum, s) => sum + s.count, 0);
  const all = document.createElement("li");
  const allButton = sessionButton(
    MONTH_KEY_PREFIX + state.month,
    "この月のすべて",
    `${total} 曲`,
    sessions.length ? `${sessions.length} 回の履歴` : "前月からの続き",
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
  const current = list.querySelector('button[aria-current="true"]');
  // Tab では一覧に 1 回だけ止まる。中は矢印キーで動く
  (current ?? allButton).tabIndex = 0;
  // 同じ月の作り直しではスクロールの位置を変えない。開いている項目が変わって外にあるときだけ、見える所まで動かす
  list.scrollTop = monthChanged ? 0 : scrollTop;
  if (moved) current?.scrollIntoView({ block: "nearest" });
  if (hadFocus) focusSessions();
}

// 一覧（左の履歴、右の曲）のキーで動く先。端で止め、動くキーでなければ -1。Page は見えている個数より 1 つ少なく動く
function listKeyTarget(key, index, count, pageSize) {
  const page = Math.max(1, pageSize - 1);
  const moved = {
    ArrowUp: index - 1,
    ArrowDown: index + 1,
    PageUp: index - page,
    PageDown: index + page,
    Home: 0,
    End: count - 1,
  }[key];
  if (moved === undefined) return -1;
  return Math.min(count - 1, Math.max(0, moved));
}

// 左の一覧の項目にフォーカスがあるとき、↑ ↓、PageUp、PageDown、Home、End でほかの項目を開く（月の中だけ。端では何もしない）
function sessionListKey(event) {
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const current = event.target.closest("button[data-key]");
  if (!current) return;
  const list = $("session-list");
  const buttons = [...list.querySelectorAll("button[data-key]")];
  const index = buttons.indexOf(current);
  const pageSize = Math.floor(list.clientHeight / Math.max(1, current.offsetHeight));
  const target = listKeyTarget(event.key, index, buttons.length, pageSize);
  if (target < 0) return;
  // 既定のスクロールは止める（動く先が無いときも、一覧だけが動かないように）
  event.preventDefault();
  if (target !== index) buttons[target].click();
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

// Rewind のカレンダーで日を押したとき（host.rs の open_session_script が知らせる）。その履歴を月ごと開く。
// ダイアログを開いている間は、前に出るだけにする
async function showSession({ key, source }) {
  if (state.busy || document.querySelector("dialog[open]")) return;
  if (source && source !== lastStatus?.history) {
    const target = HISTORIES.find((item) => item.source === source);
    if (target && !lastStatus?.bundle) await selectSource(target.id, key);
    return;
  }
  // Rewind を開いた後に掛けた分は、まだ一覧に無いことがある
  if (!state.sessions.some((s) => s.key === key) && (await loadSessions()) !== true) return;
  await showSessionInMonth(key);
}

async function showSessionInMonth(key) {
  const session = state.sessions.find((s) => s.key === key);
  if (!session) {
    showToast("その日の履歴が見つかりません。Rewind を F5 で読み直してください。", [], true);
    return;
  }
  if (state.month !== monthOf(session)) setMonth(monthOf(session));
  const opened = openSession(key);
  focusSessions();
  await opened;
}

// 月のすべての曲（開始時刻がその月の曲）を出す
async function openMonth(month) {
  state.sessionKey = MONTH_KEY_PREFIX + month;
  renderSessions();
  await loadTracks({ kind: "month", month }, `${monthText(month)}のすべて`);
}

// ---- 曲の一覧 ----

let lastQuery = null;
// 今出している曲の一覧（query を文字列にしたもの）。同じ一覧の読み直しかを見分ける。
// 見出しは曲が増えると変わる（最後の曲の時刻が入る）ので、比べるのに使わない
let shownQuery = null;
// 最後に出した list_tracks の番号。古い要求の応答は捨てる（preview.js の load と同じ考え方）
let tracksRequest = 0;
// 1 つずつ読む。アプリの側が書き出しに使う一覧（最後に読み終えたもの）を、画面の一覧とずらさないためでもある
const listTracks = newestOnly((query) => call("list_tracks", query));

// auto：自動の読み直しなら、読めなくても今の一覧を残し、中身が同じなら描き直さない
async function loadTracks(query, title, { auto = false } = {}) {
  lastQuery = { query, title };
  const token = ++tracksRequest;
  const result = await withStatusPolling(listTracks(query));
  if (token !== tracksRequest) return;
  if (rewindYearStale) refreshRewindYear();
  await refreshStatus();
  if (auto) await pointerReleased();
  if (token !== tracksRequest) return;
  if (auto && shownQuery === JSON.stringify(query)) {
    if (!result.ok) return;
    if (result.playedTime.seconds === state.playedSec &&
        result.playedTime.source === state.timeSource && sameJson(result.tracks, state.tracks)) return;
  }
  if (!result.ok) {
    showToast(reasonText(result.reason), [], true);
    if (!(result.reason in { bad_range: 1, bad_request: 1 })) showNotice(result.reason);
    return;
  }
  showNotice(null);
  const keepSelection = shownQuery === JSON.stringify(query);
  shownQuery = JSON.stringify(query);
  const previous = keepSelection ? new Set(state.selected) : new Set();
  // 読んでいる間に履歴の一覧が新しくなっていれば、見出し（最後の曲の時刻が入る）もそれに合わせる
  state.title = (query.kind === "session" && sessionTitle(query.key)) || title;
  state.tracks = result.tracks;
  state.playedSec = result.playedTime.seconds;
  state.timeSource = result.playedTime.source;
  const ids = new Set(state.tracks.map((t) => t.id));
  state.selected = new Set([...previous].filter((id) => ids.has(id)));
  if (!ids.has(state.baseId)) state.baseId = null;
  if (state.cursor >= state.tracks.length || !keepSelection) state.cursor = -1;
  if (state.anchor >= state.tracks.length || !keepSelection) state.anchor = -1;
  renderTracks();
  // 別の一覧に替わったら先頭から見せる（同じ一覧の読み直しでは位置を変えない）
  if (!keepSelection) $("table-wrap").scrollTop = 0;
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
  const notes = [];
  if (state.timeSource === "serato_load") notes.push("時刻はデッキに読み込んだ時刻です（実際より早いことがあります）");
  if (!lastStatus?.bundle && state.timeSource.startsWith("traktor_")) notes.push("演奏中の履歴は Traktor を終了すると読み込めます。");
  if (state.timeSource.endsWith("_default")) notes.push(`設定を読めないため、初期値の ${state.playedSec} 秒で開始時刻を求めました。`);
  $("time-note").textContent = notes.join(" ");
  $("time-note").hidden = !notes.length || !state.tracks.length;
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
    const previous = state.tracks[index - 1];
    if (previous && trackBreak(previous, track)) {
      row.classList.add("break");
      gapCell.title = hasLength(previous)
        ? "前の曲の終了予定から 30 秒以上空いています"
        : "前の曲の長さが不明で、開始時刻が 10 分以上離れています";
    }
    if (track.spotify || track.unknown) row.children[4].classList.add("dim");
  });
  body.append(fragment);
  markSelectionEdges();
  layoutTimeline();
  renderSelectionInfo();
}

function renderSelectionInfo() {
  const count = state.selected.size;
  $("edit-button").disabled = !count;
  const total = state.tracks.length;
  let text = "";
  if (count) {
    const seconds = selectedPlaySeconds(state.tracks, timeline.bars, state.selected);
    text = `${count} / ${total} 曲を選択中 ・ 推定プレイ時間 ${formatOffset(seconds, false)}`;
  } else if (total) {
    text = `${total} 曲 ・ 曲を選ぶと書き出せます`;
  }
  $("selection-info").textContent = text;
  $("selection-info").title = count
    ? "選んだ曲の帯の合計です。曲の長さと次の曲までの間隔の短い方を使い、曲の長さが不明なときは間隔などから推定します。"
    : "";
}

// ---- 曲の表の上の帯（描くのは timeline.js） ----

// 今の帯の並び。曲か幅が変わったら作り直す
let timeline = { bars: [], groups: [], ticks: [] };

function layoutTimeline() {
  const canvas = $("timeline");
  canvas.hidden = state.tracks.length === 0;
  timeline = timelineLayout(state.tracks, canvas.clientWidth, state.playedSec);
  paintTimeline();
}

function paintTimeline() {
  const canvas = $("timeline");
  if (canvas.hidden) return;
  drawTimeline(canvas, timeline, {
    selected: (index) => state.selected.has(state.tracks[index].id),
    base: baseIndex(),
  });
}

// 帯の上のマウスの位置にある曲。切れ目の上なら -1
function timelineIndex(event) {
  const rect = $("timeline").getBoundingClientRect();
  return timelineHit(timeline.bars, event.clientX - rect.left);
}

function showRow(index) {
  $("track-body").rows[index]?.scrollIntoView({ block: "nearest" });
}

// 普通のクリックは前後につながる曲をまとめて選ぶ。修飾キーとドラッグは曲単位のまま。
let timelineOrigin = null;
function timelineDown(event) {
  const index = timelineIndex(event);
  if (event.button !== 0 || index < 0) return;
  // フォーカスは表に置く（続けてキーで動かせるように）
  event.preventDefault();
  focusTracks();
  timelineOrigin = { x: event.clientX, y: event.clientY };
  if (event.shiftKey || event.ctrlKey) {
    clickRow(index, event);
  } else {
    const { first, last } = timeline.bars[index];
    selectRange(first, last, false);
    state.anchor = index;
    state.cursor = index;
    updateRowStates();
  }
  showRow(index);
}

function timelineMove(event) {
  const index = timelineIndex(event);
  const canvas = $("timeline");
  const track = state.tracks[index];
  if (track) {
    const { first, last, duration } = timeline.bars[index];
    let length = "長さ不明・推定表示";
    if (hasLength(track)) {
      length = `曲長 ${formatGap(track.lengthSec)}`;
      if (duration < micros(track.lengthSec)) length += `・次の曲まで ${formatGap(duration / US_PER_SEC)}`;
    }
    const selection = first === last ? "この曲" : `${first + 1}〜${last + 1} 曲目（${last - first + 1} 曲）`;
    canvas.title = `${index + 1}. ${track.title}${track.artist ? ` / ${track.artist}` : ""}（${track.clock}・${length}）\nクリックで${selection}を選択、ドラッグで範囲を選択`;
  } else {
    canvas.title = "";
  }
  if (!canvas.hasPointerCapture(event.pointerId) || index < 0 || index === state.cursor || state.anchor < 0) return;
  if (timelineOrigin && Math.hypot(event.clientX - timelineOrigin.x, event.clientY - timelineOrigin.y) < 3) return;
  timelineOrigin = null;
  selectRange(state.anchor, index, event.ctrlKey);
  state.cursor = index;
  updateRowStates();
  showRow(index);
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
  markSelectionEdges();
  paintTimeline();
  renderSelectionInfo();
}

// 続けて選んだ行を 1 つの面に見せるため、かたまりの最初と最後の行に印を付ける（その角だけを丸める）
function markSelectionEdges() {
  const selected = state.tracks.map((track) => state.selected.has(track.id));
  for (const row of $("track-body").rows) {
    const index = Number(row.dataset.index);
    row.classList.toggle("sel-first", selected[index] && !selected[index - 1]);
    row.classList.toggle("sel-last", selected[index] && !selected[index + 1]);
  }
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

function clearSelection() {
  state.selected.clear();
  updateRowStates();
}

// index の曲を 0:00 にする。-1 なら指定を解除する（選んだ範囲の最初の曲が 0:00）
function setBase(index) {
  state.baseId = index >= 0 ? state.tracks[index].id : null;
  updateRowStates();
}

// カーソルを next の曲へ動かす。extend（Shift）なら範囲を選び、keep（Ctrl）なら今の選択を残す
function moveCursor(next, extend, keep) {
  if (extend) {
    if (state.anchor < 0) state.anchor = state.cursor < 0 ? next : state.cursor;
    selectRange(state.anchor, next, keep);
  } else if (!keep) {
    state.selected = new Set([state.tracks[next].id]);
    state.anchor = next;
  }
  state.cursor = next;
  updateRowStates();
  showRow(next);
}

// Space はカーソルの曲を選び、Ctrl+Space はカーソルの曲の選択だけを切り替える（クリック、Ctrl+クリックと同じ）
function selectAtCursor(toggle) {
  if (state.cursor < 0) return;
  clickRow(state.cursor, { shiftKey: false, ctrlKey: toggle });
}

// 曲の一覧のキー。動き方はエクスプローラーの一覧と同じ
function trackListKey(event) {
  const body = $("track-body");
  if (event.key === "ContextMenu" || (event.key === "F10" && event.shiftKey)) {
    event.preventDefault();
    const row = body.rows[state.cursor >= 0 ? state.cursor : 0];
    const rect = row ? row.getBoundingClientRect() : body.getBoundingClientRect();
    openMenu(rect.left + 40, rect.bottom, state.cursor, true);
    return;
  }
  if (event.altKey || event.metaKey) return;
  if (event.key === " ") {
    event.preventDefault();
    selectAtCursor(event.ctrlKey);
    return;
  }
  const rowHeight = Math.max(1, body.rows[0]?.offsetHeight ?? 1);
  const pageSize = Math.floor(($("table-wrap").clientHeight - $("track-table").tHead.offsetHeight) / rowHeight);
  const target = listKeyTarget(event.key, state.cursor, state.tracks.length, pageSize);
  if (target < 0) return;
  event.preventDefault();
  moveCursor(target, event.shiftKey, event.ctrlKey);
}

// 曲の下の空いている所を押したら、選択を外す
function clickEmptyArea(event) {
  const wrap = $("table-wrap");
  if (event.button !== 0 || event.target !== wrap) return;
  // スクロールバーの上は除く
  if (event.offsetX >= wrap.clientWidth || event.offsetY >= wrap.clientHeight) return;
  event.preventDefault();
  if (!event.shiftKey && !event.ctrlKey) clearSelection();
  $("track-body").focus({ preventScroll: true });
}

function selectedIds() {
  return state.tracks.filter((t) => state.selected.has(t.id)).map((t) => t.id);
}

// ---- 右クリックのメニュー ----

// メニューを閉じたときにフォーカスを戻す先（開いた一覧）
let menuReturn = null;

function focusTracks() {
  $("track-body").focus({ preventScroll: true });
}

// 選んだ曲の書き出しの項目を menu に並べる
function appendExportItems(menu) {
  const count = state.selected.size;
  menu.append(menuLabel(count ? `${count} 曲を書き出す` : "曲を選んでください"));
  for (const group of MENU) {
    const sep = document.createElement("div");
    sep.className = "menu-sep";
    menu.append(sep, menuLabel(group.label));
    for (const item of group.items) {
      const run = () => runExport(item.action, item.format);
      menu.append(menuButton(item.label, count === 0, run, closeMenu, item.shortcut));
    }
  }
}

// 曲の右クリックのメニュー
function openMenu(x, y, rowIndex, byKeyboard) {
  menuReturn = focusTracks;
  const menu = $("menu");
  menu.textContent = "";
  appendExportItems(menu);
  const sep = document.createElement("div");
  sep.className = "menu-sep";
  menu.append(sep);
  menu.append(
    menuButton("この曲を 0:00 にする", rowIndex < 0, () => setBase(rowIndex), closeMenu),
  );
  menu.append(
    menuButton("0:00 の指定を解除", state.baseId === null, () => setBase(-1), closeMenu),
  );
  placeMenu(menu, x, y, byKeyboard);
}

// 見出しの右の「書き出し」。右クリックのメニューの書き出しの部分を、ボタンの下に右をそろえて出す
function openExportMenu(event) {
  const button = $("export-button");
  // 開いているときに押したら閉じる（押した時点で document の mousedown が閉じている）
  if (exportMenuWasOpen && event.detail !== 0) return;
  menuReturn = () => button.focus({ preventScroll: true });
  const menu = $("menu");
  menu.textContent = "";
  appendExportItems(menu);
  menu.hidden = false;
  const rect = button.getBoundingClientRect();
  // キーで押したクリックは detail が 0
  placeMenu(menu, rect.right - menu.getBoundingClientRect().width, rect.bottom + 4, event.detail === 0);
  button.setAttribute("aria-expanded", "true");
}

let exportMenuWasOpen = false;

// メニューを、画面からはみ出さない位置に出す
function placeMenu(menu, x, y, byKeyboard) {
  menu.hidden = false;
  const rect = menu.getBoundingClientRect();
  const left = Math.min(x, window.innerWidth - rect.width - 4);
  const top = Math.min(y, window.innerHeight - rect.height - 4);
  menu.style.left = `${Math.max(4, left)}px`;
  menu.style.top = `${Math.max(4, top)}px`;
  focusMenu(menu, byKeyboard);
}

// 左の一覧の項目（月のすべて、1 つの履歴）のメニュー
function openSessionMenu(x, y, key, byKeyboard) {
  const { query, title } = sessionQuery(key);
  // 一覧は作り直されることがあるので、項目は key で探し直す
  menuReturn = () => {
    const button = [...$("session-list").querySelectorAll("button[data-key]")].find((b) => b.dataset.key === key);
    if (button) button.focus({ preventScroll: true });
    else focusSessions();
  };
  const menu = $("menu");
  menu.textContent = "";
  menu.append(menuLabel(title));
  const sep = document.createElement("div");
  sep.className = "menu-sep";
  menu.append(sep);
  menu.append(menuButton("すべてのデータをフォルダに書き出す…", false, () => runBundleExport(query), closeMenu));
  placeMenu(menu, x, y, byKeyboard);
}

// 左の一覧の項目の key から、list_tracks の query と見出しを作る
function sessionQuery(key) {
  if (key.startsWith(MONTH_KEY_PREFIX)) {
    const month = key.slice(MONTH_KEY_PREFIX.length);
    return { query: { kind: "month", month }, title: `${monthText(month)}のすべて` };
  }
  return { query: { kind: "session", key }, title: sessionTitle(key) };
}

// 全曲の全項目とアートワークを、選んだフォルダの中の新しいフォルダへ書き出す（別の PC で読み込むため）
async function runBundleExport(query) {
  if (state.busy) return;
  state.busy = true;
  try {
    const result = await call("export_bundle", query);
    report(result, (r) => `データ一式を書き出しました（${r.count} 曲、画像 ${r.artworkCount} 枚）：${r.path}`);
  } finally {
    state.busy = false;
  }
}

function closeMenu() {
  const menu = $("menu");
  if (menu.hidden) return;
  const hadFocus = menu.contains(document.activeElement);
  menu.hidden = true;
  $("export-button").setAttribute("aria-expanded", "false");
  if (hadFocus) menuReturn?.();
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
  // 読み込んだデータは、書き出したときの DJ 名から始める
  if (initial === null && lastStatus?.bundle?.djName) initial = lastStatus.bundle.djName;
  if (initial === null) {
    // まだ入れていなければ設定の DJ 名
    const data = await call("get_settings");
    initial = (data && data.ok !== false && data.settings && data.settings.djName) || "";
  }
  const input = $("dj-dialog-name");
  input.value = initial;
  const asked = askDialog($("dj-dialog"), input);
  input.select();
  // Enter と「書き出す」は export。Esc と「キャンセル」は空
  if ((await asked) !== "export") return null;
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
      // 直した内容を残すために開き直すのをやめたときは、何も知らせない
      if (!opened.ok && opened.reason !== "cancelled") showToast(reasonText(opened.reason), [], true);
      return;
    }
    const result = await call(action === "copy" ? "copy_export" : "save_export", format, ids, options);
    const label = FORMAT_LABELS[format] || format;
    report(result, (r) =>
      action === "copy"
        ? `${label}を ${r.count} 曲分コピーしました。`
        : `${label}を ${r.count} 曲分保存しました：${r.path}`,
    );
  } finally {
    state.busy = false;
  }
}

// 選んだ曲の曲名・アーティスト・アルバムをコピーする（Ctrl+C）
function copyTracks() {
  return runExport("copy", "tracklist");
}

// Ctrl+C を、曲のコピーではなく文字のコピー（WebView の動き）に任せるか。入力欄と、トーストの文字を選んでいるとき。
// 曲の一覧にフォーカスがあれば、トーストの選択が残っていても曲をコピーする
function copiesText(target) {
  if (isTextField(target)) return true;
  return document.activeElement !== $("track-body") && String(window.getSelection() ?? "") !== "";
}

// ---- 設定 ----

async function openSettings() {
  const data = await call("get_settings");
  if (!data || data.ok === false) {
    showToast(reasonText(data && data.reason), [], true);
    return;
  }
  const s = data.settings;
  const vdj = "virtualdjSeconds" in data;
  const traktor = "traktorSeconds" in data;
  const override = traktor ? "traktorDelay" : vdj ? "virtualdjDelay" : "playedTimeOverride";
  const software = traktor ? `Traktor ${data.currentTraktor}` : vdj ? "VirtualDJ" : "rekordbox";
  const current = traktor ? data.traktorSeconds : vdj ? data.virtualdjSeconds : data.filePlayedTime;
  const fallback = traktor ? 10 : vdj ? 45 : 0;
  const versions = data.traktorVersions ?? [];
  const version = $("traktor-version");
  $("traktor-version-row").hidden = versions.length < 2;
  version.replaceChildren(new Option(`自動（${versions[0] ?? ""}）`, ""), ...versions.map((v) => new Option(v, v)));
  version.value = versions.includes(s.traktorVersion) ? s.traktorVersion : "";
  version.onchange = () => {
    const target = version.value || versions[0];
    $("played-file-label").textContent = target === data.currentTraktor
      ? originalLabel
      : `Traktor ${target} の設定を使う（保存後に読み込み）`;
  };
  $("played-manual").dataset.override = override;
  const manual = s[override] != null;
  for (const radio of document.querySelectorAll('input[name="played-mode"]')) {
    radio.checked = radio.value === (manual ? "manual" : "file");
  }
  const originalLabel =
    current === null
      ? `${software} の設定を使う（読めないため ${fallback} 秒）`
      : `${software} の設定を使う（現在 ${current} 秒）`;
  $("played-file-label").textContent = originalLabel;
  $("played-manual").value = String(s[override] ?? current ?? (fallback || 15));
  selectZone(s.displayTimeZone);
  $("dj-name").value = s.djName ?? "";
  for (const radio of document.querySelectorAll('input[name="key-notation"]')) {
    radio.checked = radio.value === s.keyNotation;
  }
  $("db-path").value = s.dbPathOverride ?? "";
  $("db-path").placeholder = data.dbPath ?? "";
  $("key-sources").value = s.keySources.join("\n");
  $("settings-error").hidden = true;
  await renderKeyState();
  // 続けて押されて、先の 1 回がもう開いていたら何もしない
  if ($("settings-dialog").open) return;
  // ふだんは畳んでおき、データベースを開けないときだけ、直す欄を見せる
  const failed = lastStatus?.history === "rekordbox" && !lastStatus.bundle && SETTINGS_REASONS.has(lastStatus.source.lastError);
  $("db-settings").open = failed;
  $("settings-dialog").showModal();
  $("settings-body").scrollTop = 0;
  if (failed) $("db-settings").scrollIntoView({ block: "start" });
  // スクロールする高さでは枠そのものにフォーカスが入るので、最初に触る欄を決める
  const first = !failed
    ? document.querySelector('input[name="played-mode"]:checked')
    : $($("manual-key").hidden ? "db-path" : "key-input");
  first.focus({ preventScroll: true });
}

// 画面のテーマ。選ぶとすぐ、開いているすべてのウィンドウに反映して保存する
async function chooseTheme(theme) {
  const result = await call("set_settings", { theme });
  if (!result.ok) showToast(reasonText(result.reason), [], true);
  await refreshStatus();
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
  // 全角の数字も受ける
  const typed = $("played-manual").value.normalize("NFKC").trim();
  const seconds = Number(typed);
  if (manual && !/^\d{1,4}$/.test(typed)) {
    $("settings-error").textContent = "秒数は 0〜9999 の整数で入力してください。";
    $("settings-error").hidden = false;
    $("played-manual").focus();
    return;
  }
  const keySources = $("key-sources")
    .value.split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line !== "");
  // Rust 側（settings.rs の is_https_url）は https でない行を捨てる。保存の後にそのことを知らせる
  const dropped = keySources.filter((line) => !isHttpsUrl(line)).length;
  const result = await call("set_settings", {
    ...($("traktor-version-row").hidden ? {} : { traktorVersion: $("traktor-version").value || null }),
    [$("played-manual").dataset.override]: manual ? seconds : null,
    displayTimeZone: $("time-zone").value,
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
  if (result.settings.displayTimeZone !== $("time-zone").value) {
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

// ---- 取り込んだデータ ----

async function loadLibrary() {
  const result = await call("list_library");
  state.library = result.ok ? result.entries : [];
  renderSourceSelect();
}

// 一覧の出どころ（どの履歴か、取り込んだデータか）が変わったときに、出している曲と選択を捨てる
function clearTracks() {
  tracksRequest++;
  lastQuery = null;
  shownQuery = null;
  state.sessionKey = null;
  state.title = "";
  state.tracks = [];
  state.selected = new Set();
  state.anchor = -1;
  state.cursor = -1;
  state.baseId = null;
  renderTracks();
}

// 出どころが変わった後に、履歴を読み直して最初の一覧を出す。month があればその月のすべて、無ければ最新の履歴
async function showNewSource(month, key) {
  clearTracks();
  const ok = await loadSessions();
  if (ok === null) return;
  if (!ok) {
    setMonth(null);
    return;
  }
  if (key) return showSessionInMonth(key);
  if (month && historyMonths().includes(month)) {
    setMonth(month);
    await openMonth(month);
    return;
  }
  const first = state.sessions[0];
  setMonth(first ? monthOf(first) : null);
  if (first) await openSession(first.key);
}

// 書き出したデータ一式のフォルダを選んで取り込み（このアプリの中に写す）、履歴の代わりに一覧へ出す
async function importBundle() {
  if (state.busy) return;
  state.busy = true;
  try {
    const result = await withStatusPolling(call("import_bundle"));
    await refreshStatus();
    report(result, (r) =>
      r.existed
        ? `同じデータを取り込み済みのため、${r.name} を開きました。`
        : `${r.name} を取り込みました（${r.count} 曲）。`,
    );
    if (!result.ok) return;
    await loadLibrary();
    await showNewSource(result.month);
  } finally {
    state.busy = false;
  }
}

// 左の上の欄で選んだデータを出す
function changeSource() {
  return selectSource($("source-select").value);
}

// 一覧に出すデータを切り替える。id は HISTORIES の id か、取り込んだデータの ID
async function selectSource(id, key) {
  if (state.busy) {
    renderSourceSelect();
    return;
  }
  const history = HISTORIES.find((item) => item.id === id);
  state.busy = true;
  try {
    const result = await (history ? call("open_history", history.source) : call("open_library", id));
    if (!result.ok) {
      showToast(reasonText(result.reason), [], true);
      await refreshStatus();
      await loadLibrary();
      return;
    }
    await showNewSource(result.month, key);
  } finally {
    state.busy = false;
  }
}

// 出している取り込んだデータを、確かめてから削除する。元のフォルダと DJ ソフトの履歴は消さない
async function deleteBundle() {
  const id = lastStatus?.bundle?.id;
  if (state.busy || !id) return;
  state.busy = true;
  try {
    $("delete-dialog-text").textContent = `${id} を削除します。`;
    if ((await askDialog($("delete-dialog"), $("delete-cancel"))) !== "delete") return;
    const result = await call("delete_library", id);
    report(result, () => `${id} を削除しました。`);
    await loadLibrary();
    // 失敗しても、出していたデータからは元の履歴に戻っている（switched）
    if (result.switched) await showNewSource(null);
  } finally {
    state.busy = false;
  }
}

async function closeBundle() {
  if (state.busy) return;
  state.busy = true;
  try {
    await call("open_history", null);
    await showNewSource(null);
  } finally {
    state.busy = false;
  }
}

// ---- メインメニュー ----

// メニューのバーの状態。変えるのはこの節の関数だけ（menubar.js は描いて、クリックを渡すだけ）
const menubar = {
  // 開いているメニューの番号。閉じていれば -1
  open: -1,
  // キーでバーに移ったときに選んでいるメニューの番号（開いていなくても）。使っていなければ -1
  active: -1,
  // 開いたメニューで光らせている項目の番号
  item: -1,
  // Alt だけを押している間 true（離したときにバーへ移る）
  altDown: false,
  model: [],
};

// メニューの中身。押せるか、どれを選んでいるかは、開くたびに今の状態から決める
function menuModel() {
  const count = state.selected.size;
  const bundleId = lastStatus?.bundle?.id ?? "";
  const months = historyMonths();
  const exportItems = [{ heading: true, label: count ? `${count} 曲を書き出す` : "曲を選んでください" }];
  for (const group of MENU) {
    exportItems.push({ separator: true }, { heading: true, label: group.label });
    for (const item of group.items) {
      exportItems.push({
        label: item.label,
        shortcut: item.shortcut,
        disabled: count === 0,
        run: () => runExport(item.action, item.format),
      });
    }
  }
  const sources = [
    ...histories().map(({ id, label }) => ({ label, checked: id === currentSource(), run: () => selectSource(id) })),
    ...state.library.map((entry) => ({
      label: entry.id,
      checked: entry.id === bundleId,
      run: () => selectSource(entry.id),
    })),
  ];
  const themes = [
    ["system", "Windows の設定に合わせる"],
    ["light", "ライト"],
    ["dark", "ダーク"],
  ].map(([theme, label]) => ({ label, checked: lastStatus?.theme === theme, run: () => chooseTheme(theme) }));
  const update = lastStatus?.update;
  return [
    {
      label: "ファイル",
      key: "F",
      items: [
        { label: "データを取り込む…", run: importBundle },
        {
          label: "表示中の一覧のデータ一式を書き出す…",
          disabled: !state.sessionKey,
          run: () => runBundleExport(sessionQuery(state.sessionKey).query),
        },
        { separator: true },
        { label: "終了", shortcut: "Alt+F4", run: quitApp },
      ],
    },
    {
      label: "編集",
      key: "E",
      items: [
        { label: "曲をコピー", shortcut: "Ctrl+C", disabled: count === 0, run: copyTracks },
        { separator: true },
        { label: "すべて選択", shortcut: "Ctrl+A", disabled: !state.tracks.length, run: selectAll },
        { label: "選択を解除", shortcut: "Esc", disabled: count === 0, run: clearSelection },
        { separator: true },
        { label: "カーソルの曲を 0:00 にする", disabled: state.cursor < 0, run: () => setBase(state.cursor) },
        { label: "0:00 の指定を解除", disabled: state.baseId === null, run: () => setBase(-1) },
        { separator: true },
        { label: "設定…", shortcut: "Ctrl+,", run: openSettings },
      ],
    },
    {
      label: "表示",
      key: "V",
      items: [
        { label: "再読み込み", shortcut: "F5", run: reload },
        { separator: true },
        {
          label: "前の月",
          disabled: !state.month || state.month <= months[months.length - 1],
          run: () => stepMonth(-1),
        },
        { label: "次の月", disabled: !state.month || state.month >= months[0], run: () => stepMonth(1) },
        { separator: true },
        { label: "Rewind（1 年のまとめ）…", run: openRanking },
        { label: "テンプレートの管理…", run: openTemplateManager },
        { separator: true },
        { heading: true, label: "画面のテーマ" },
        ...themes,
        { separator: true },
        { heading: true, label: "一覧に出すデータ" },
        ...sources,
        { separator: true },
        { label: "この取り込んだデータを削除…", disabled: !bundleId, run: deleteBundle },
      ],
    },
    { label: "書き出し", key: "X", items: exportItems },
    {
      label: "ヘルプ",
      key: "H",
      items: [
        {
          label: update?.ready ? `v${update.version} に更新して再起動` : "新しい版はありません",
          disabled: !update?.ready || applyingUpdate,
          run: applyUpdate,
        },
        { separator: true },
        { label: "Mixliner について…", run: openAbout },
      ],
    },
  ];
}

const MENUBAR_HANDLERS = {
  top: (index) => (menubar.open === index ? closeMenubar() : openMenubar(index, -1)),
  hoverTop: (index) => {
    if (menubar.open >= 0) {
      if (menubar.open !== index) openMenubar(index, -1);
    } else if (menubar.active >= 0 && menubar.active !== index) {
      menubar.active = index;
      renderMenu();
    }
  },
  item: (index) => activateMenuItem(index),
  hoverItem: (index) => {
    if (menubar.item === index) return;
    menubar.item = index;
    renderMenu();
  },
};

function renderMenu() {
  menubar.model = menuModel();
  renderMenubar($("menubar"), $("menubar-panel"), menubar.model, menubar, MENUBAR_HANDLERS);
}

function menubarEngaged() {
  return menubar.open >= 0 || menubar.active >= 0;
}

// 押せる項目の番号
function enabledItems(index) {
  const items = menubar.model[index]?.items ?? [];
  return items.flatMap((item, i) => (item.run && !item.disabled ? [i] : []));
}

function openMenubar(index, item) {
  closeMenu();
  closeMonthPicker();
  menubar.open = index;
  menubar.active = index;
  menubar.item = item;
  renderMenu();
}

// キーで開くときは、最初（up なら最後）の押せる項目を光らせる
function openMenubarByKey(index, last) {
  menubar.model = menuModel();
  const enabled = enabledItems(index);
  openMenubar(index, (last ? enabled[enabled.length - 1] : enabled[0]) ?? -1);
  revealMenuItem();
}

// 項目が多くてスクロールするメニューで、キーで光らせた項目を見える所へ出す
function revealMenuItem() {
  $("menubar-panel").querySelector(".is-active")?.scrollIntoView({ block: "nearest" });
}

function closeMenubar() {
  if (!menubarEngaged()) return;
  menubar.open = -1;
  menubar.active = -1;
  menubar.item = -1;
  renderMenu();
}

function moveMenuItem(delta) {
  const enabled = enabledItems(menubar.open);
  if (!enabled.length) return;
  const at = enabled.indexOf(menubar.item);
  const next = at < 0 ? (delta > 0 ? 0 : enabled.length - 1) : (at + delta + enabled.length) % enabled.length;
  menubar.item = enabled[next];
  renderMenu();
  revealMenuItem();
}

// 項目を押した。メニューを閉じてから、その処理を始める（処理は state.busy で 1 つずつ）
function activateMenuItem(index) {
  const item = menubar.model[menubar.open]?.items[index];
  if (!item || !item.run || item.disabled) return;
  closeMenubar();
  item.run();
}

function consumeKey(event) {
  event.preventDefault();
  event.stopPropagation();
}

// メニューのキー操作。ウィンドウで先に受け、メニューを使っている間は一覧へ渡さない。
// Alt か F10 でバーへ、Alt+文字でそのメニューへ。←→ でメニュー、↑↓ と Home、End で項目、Enter で実行、Esc で閉じる
function menubarKey(event) {
  if (isImeKey(event) || document.querySelector("dialog[open]")) return;
  const key = event.key;
  // Alt の押下そのものは止めない（Alt+F4 などを OS へ通すため）
  if (key === "Alt") {
    if (!event.repeat) menubar.altDown = true;
    return;
  }
  menubar.altDown = false;
  const model = menubar.model;
  const byLetter = (letter) => model.findIndex((menu) => menu.key.toLowerCase() === letter.toLowerCase());
  if (event.altKey && !event.ctrlKey && key.length === 1) {
    const index = byLetter(key);
    if (index >= 0) {
      consumeKey(event);
      openMenubarByKey(index, false);
    }
    return;
  }
  if (key === "F10" && !event.shiftKey && !event.ctrlKey && !event.altKey) {
    consumeKey(event);
    if (menubarEngaged()) {
      closeMenubar();
    } else {
      closeMenu();
      menubar.active = 0;
      renderMenu();
    }
    return;
  }
  // Alt との組み合わせ（Alt+F4 など）は、メニューを使っている間も OS へ通す
  if (!menubarEngaged() || event.altKey) return;
  consumeKey(event);
  const current = menubar.open >= 0 ? menubar.open : menubar.active;
  if (key === "Escape" || key === "Tab") {
    closeMenubar();
  } else if (key === "ArrowLeft" || key === "ArrowRight") {
    const next = (current + (key === "ArrowRight" ? 1 : -1) + model.length) % model.length;
    if (menubar.open >= 0) {
      openMenubarByKey(next, false);
    } else {
      menubar.active = next;
      renderMenu();
    }
  } else if (key === "ArrowDown" || key === "ArrowUp") {
    if (menubar.open >= 0) moveMenuItem(key === "ArrowDown" ? 1 : -1);
    else openMenubarByKey(current, key === "ArrowUp");
  } else if ((key === "Home" || key === "End") && menubar.open >= 0) {
    openMenubarByKey(current, key === "End");
  } else if (key === "Enter" || key === " ") {
    if (menubar.open >= 0) activateMenuItem(menubar.item);
    else openMenubarByKey(current, false);
  } else if (key.length === 1 && menubar.open < 0 && byLetter(key) >= 0) {
    openMenubarByKey(byLetter(key), false);
  }
}

// Alt だけを押して離したら、バーへ移る（使っていたら閉じる）
function menubarKeyUp(event) {
  if (event.key !== "Alt" || !menubar.altDown) return;
  menubar.altDown = false;
  if (document.querySelector("dialog[open]")) return;
  event.preventDefault();
  if (menubarEngaged()) {
    closeMenubar();
  } else {
    closeMenu();
    menubar.active = 0;
    renderMenu();
  }
}

// ---- 読み込み ----

async function reload() {
  const library = loadLibrary();
  const ok = await loadSessions({ retryKey: true });
  await library;
  if (ok === null) return;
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
  if (!key) clearTracks();
  if (key) {
    state.sessionKey = key;
    const session = state.sessions.find((s) => s.key === key);
    if (session && monthOf(session) !== state.month) setMonth(monthOf(session));
    renderSessions();
    await loadTracks({ kind: "session", key }, sessionTitle(key));
  }
}

// ウィンドウに戻ってきたときの読み直し。DJ ソフトで掛けた曲を、F5 を押さなくても出す。
// 見ている月、開いている履歴、選択、スクロールの位置は変えない
async function autoReload() {
  // 取り込んだデータは変わらない
  if (sessionsLoading > 0 || lastStatus?.bundle) return;
  const before = tracksRequest;
  if (!(await loadSessions({ auto: true }))) return;
  const query = lastQuery?.query;
  const opened =
    query?.kind === "month"
      ? historyMonths().includes(query.month)
      : state.sessions.some((session) => session.key === query?.key);
  // まだ何も出せていなかったか、出していた履歴が無くなったときは、F5 と同じように選び直す
  if (!opened || !historyMonths().includes(state.month)) {
    await reload();
    return;
  }
  renderMonthBar();
  // 待つ間に別の履歴が開かれていれば（戻るクリックで選んだなど）、もう新しい曲を読んでいる。
  // 重ねて読むと、先の結果が捨てられて表示が遅れる
  if (tracksRequest !== before) return;
  await loadTracks(query, query.kind === "month" ? lastQuery.title : sessionTitle(query.key), { auto: true });
}

function sameJson(a, b) {
  return JSON.stringify(a) === JSON.stringify(b);
}

// マウスのボタンが離れるまで待つ。ウィンドウに戻るクリックの途中で一覧を作り直すと、
// 押した項目が無くなって、そのクリックが効かないため
let pointerHeld = false;
let pointerWaiters = [];

function pointerReleased() {
  return pointerHeld ? new Promise((resolve) => pointerWaiters.push(resolve)) : Promise.resolve();
}

function releasePointer() {
  pointerHeld = false;
  const waiters = pointerWaiters;
  pointerWaiters = [];
  // click は pointerup の後に届くので、その後で続ける
  setTimeout(() => waiters.forEach((resolve) => resolve()));
}

// 押しても何も起きない所（見出し、余白、帯の切れ目、メニューの区切り線）では、一覧のフォーカスを外さない
// （外れると矢印キーが効かなくなるため）
function keepFocus(event) {
  if (event.defaultPrevented || document.querySelector("dialog[open]")) return;
  if (event.target.closest("button, input, select, textarea, [tabindex], .toast")) return;
  event.preventDefault();
}

function bindEvents() {
  const body = $("track-body");
  body.addEventListener("mousedown", (event) => {
    const row = event.target.closest("tr");
    if (!row || event.button !== 0) return;
    clickRow(Number(row.dataset.index), event);
  });
  // 曲の上（表の行か帯）での右クリック
  const trackMenu = (event, index) => {
    event.preventDefault();
    // 選んでいない行を右クリックしたら、その行だけを選ぶ
    if (index >= 0 && !state.selected.has(state.tracks[index].id)) {
      state.selected = new Set([state.tracks[index].id]);
      state.anchor = index;
    }
    if (index >= 0) state.cursor = index;
    updateRowStates();
    openMenu(event.clientX, event.clientY, index, false);
  };
  body.addEventListener("contextmenu", (event) => {
    const row = event.target.closest("tr");
    trackMenu(event, row ? Number(row.dataset.index) : -1);
  });
  const canvas = $("timeline");
  canvas.addEventListener("mousedown", timelineDown);
  // 押したまま帯の外へ出ても、範囲を選び続けられるように
  canvas.addEventListener("pointerdown", (event) => {
    if (event.button === 0 && timelineIndex(event) >= 0) canvas.setPointerCapture(event.pointerId);
  });
  canvas.addEventListener("pointermove", timelineMove);
  canvas.addEventListener("contextmenu", (event) => {
    const index = timelineIndex(event);
    if (index >= 0) trackMenu(event, index);
  });
  new ResizeObserver(layoutTimeline).observe(canvas);
  // 明るさのテーマが変わったら、色を取り直して描く
  window.addEventListener("themechange", paintTimeline);
  body.addEventListener("keydown", trackListKey);
  $("table-wrap").addEventListener("mousedown", clickEmptyArea);
  $("session-list").addEventListener("keydown", sessionListKey);
  // ダブルクリックの 2 回目では開き直さない（開いたばかりのウィンドウを読み直してしまう）
  $("rewind-link").addEventListener("click", (event) => {
    if (event.detail <= 1) openRanking();
  });
  // 左の一覧の右クリック（キーボードのメニューキーでも同じイベントが来る）
  $("session-list").addEventListener("contextmenu", (event) => {
    event.preventDefault();
    const button = event.target.closest("button[data-key]");
    if (!button) return;
    // キーボードから開いたときは、マウスの位置ではなく項目の下に出す
    const rect = button.getBoundingClientRect();
    const byKeyboard = event.button !== 2;
    openSessionMenu(
      byKeyboard ? rect.left + 40 : event.clientX,
      byKeyboard ? rect.bottom : event.clientY,
      button.dataset.key,
      byKeyboard,
    );
  });
  window.addEventListener("keydown", menubarKey, true);
  window.addEventListener("keyup", menubarKeyUp, true);
  document.addEventListener("mousedown", (event) => {
    // メニューは押したときに描き直すので、押した時点の並び（composedPath）で中か外かを見る
    const path = event.composedPath();
    const inMenubar = path.includes($("menubar")) || path.includes($("menubar-panel"));
    if (!inMenubar) closeMenubar();
    exportMenuWasOpen =
      $("export-button").contains(event.target) && $("export-button").getAttribute("aria-expanded") === "true";
    if (!$("menu").contains(event.target)) closeMenu();
    const insidePicker = $("month-picker").contains(event.target) || $("month-label").contains(event.target);
    if (!insidePicker) closeMonthPicker();
    keepFocus(event);
  });
  $("menu").addEventListener("keydown", (event) => menuListKey(event, $("menu"), closeMenu));
  $("menu").addEventListener("mouseleave", () => {
    if (!$("menu").hidden) focusMenu($("menu"), false);
  });
  window.addEventListener("focus", autoReload);
  window.addEventListener("opensession", (event) => showSession(event.detail));
  window.addEventListener("pointerdown", () => (pointerHeld = true), true);
  window.addEventListener("pointerup", releasePointer, true);
  window.addEventListener("pointercancel", releasePointer, true);
  window.addEventListener("blur", () => {
    releasePointer();
    menubar.altDown = false;
    closeMenubar();
    closeMenu();
    closeMonthPicker();
  });
  window.addEventListener("resize", () => {
    closeMenubar();
    closeMenu();
    // 拡大率だけが変わったとき（別のモニターへ移したなど）も描き直す
    paintTimeline();
  });
  document.addEventListener("keydown", (event) => {
    // ダイアログを開いている間は、後ろの一覧を動かさない（Esc はダイアログを閉じるだけ）
    if (document.querySelector("dialog[open]")) {
      if (event.key === "F5") event.preventDefault();
      return;
    }
    if (event.key === "F5") {
      event.preventDefault();
      // 押し続けている間の繰り返しでは読み直さない
      if (!event.repeat) reload();
    } else if (event.key === "," && event.ctrlKey && !event.shiftKey && !event.altKey) {
      event.preventDefault();
      if (!event.repeat) openSettings();
    } else if (event.key.toLowerCase() === "a" && event.ctrlKey && !isTextField(event.target)) {
      event.preventDefault();
      selectAll();
    } else if (event.key.toLowerCase() === "c" && event.ctrlKey && !event.shiftKey && !event.altKey) {
      if (copiesText(event.target)) return;
      event.preventDefault();
      if (!event.repeat) copyTracks();
    } else if (event.key === "Escape" && state.pickerYear !== null) {
      closeMonthPicker();
    } else if (event.key === "Escape" && !isTextField(event.target)) {
      clearSelection();
    }
  });
  bindToast();
  $("close-bundle").addEventListener("click", closeBundle);
  $("delete-bundle").addEventListener("click", deleteBundle);
  $("delete-cancel").addEventListener("click", () => $("delete-dialog").close());
  $("source-select").addEventListener("change", changeSource);
  $("apply-update").addEventListener("click", applyUpdate);
  $("export-button").addEventListener("click", openExportMenu);
  $("edit-button").addEventListener("click", (event) => {
    if (event.detail <= 1) runExport("preview", "html");
  });
  $("about-dialog").addEventListener("click", openLink);
  $("settings-form").addEventListener("submit", saveSettings);
  $("settings-cancel").addEventListener("click", () => $("settings-dialog").close());
  // 開いた項目が下に隠れたら、見える所までスクロールする
  $("db-settings").addEventListener("toggle", () => {
    if ($("db-settings").open) $("db-settings").scrollIntoView({ block: "nearest" });
  });
  $("dj-cancel").addEventListener("click", () => $("dj-dialog").close());
  // 秒数の欄を押すか値を変えたら「手動で指定」にする。Tab で通っただけ（focus）では変えない
  for (const type of ["pointerdown", "input"]) {
    $("played-manual").addEventListener(type, () => {
      const manual = document.querySelector('input[name="played-mode"][value="manual"]');
      if (manual) manual.checked = true;
    });
  }
  $("month-prev").addEventListener("click", () => stepMonth(-1));
  $("month-next").addEventListener("click", () => stepMonth(1));
  $("month-label").addEventListener("click", openMonthPicker);
  $("month-grid").addEventListener("keydown", monthGridKey);
  $("year-prev").addEventListener("click", () => stepPickerYear(-1));
  $("year-next").addEventListener("click", () => stepPickerYear(1));
  $("key-submit").addEventListener("click", submitManualKey);
  $("key-input").addEventListener("keydown", (event) => {
    if (isImeKey(event)) return;
    if (event.key === "Enter") {
      event.preventDefault();
      submitManualKey();
    }
  });
  $("notice-settings").addEventListener("click", openSettings);
}

// 時刻帯の欄で name を選ぶ。選択肢に無ければ「よく使う」の先頭に足す
function selectZone(name) {
  const select = $("time-zone");
  if (![...select.options].some((option) => option.value === name)) $("zones").prepend(new Option(name, name));
  select.value = name;
}

// 時刻帯の選択肢に、PC の時刻帯と、「よく使う」のほかのすべてを足す
function addZones() {
  try {
    selectZone(Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC");
    const all = document.createElement("optgroup");
    all.label = "すべて";
    all.append(...Intl.supportedValuesOf("timeZone").map((name) => new Option(name, name)));
    $("time-zone").append(all);
  } catch {
    // 取れなければ「よく使う」だけにする
  }
}

function start() {
  guardBrowserBehavior();
  addZones();
  bindEvents();
  renderMenu();
  // 最初の一覧が出たら、そのままキーで動かせるよう左の一覧にフォーカスを置く（待つ間に人が触っていなければ）
  reload().then(() => {
    if (document.activeElement === document.body) focusSessions();
  });
  watchUpdate();
}

onReady(start);
