// Rewind のカレンダー。1 マスが 1 日で、列が週、行が月曜から日曜。色の濃さは DJ した時間の段階（get_ranking の level）。
// ここは並べて描き、キーで移る先を返すだけ。マスの説明の文と、押したときの動きは ranking.js が決める。
"use strict";

const CALENDAR_WEEKDAYS = ["月", "火", "水", "木", "金", "土", "日"];
// 行の名前を出す曜日（すべて出すと、狭い幅で重なる）
const CALENDAR_ROW_LABELS = [0, 2, 4, 6];
// 月の名前どうしの最小の間隔（列）。最初の月が月末の数日だけのときに、次の月と重ならないように
const CALENDAR_MONTH_GAP = 3;
const DAY_MS = 86400000;

// 日付の計算はすべて UTC で行う（PC の時刻帯の夏時間で 1 日ずれないように）
function parseDay(text) {
  const [year, month, day] = text.split("-").map(Number);
  return Date.UTC(year, month - 1, day);
}

// 月曜が 0
function weekdayOf(ms) {
  return (new Date(ms).getUTCDay() + 6) % 7;
}

// first から last までの 1 日ずつの { date, week, weekday, month, dayOfMonth }
function calendarCells(first, last) {
  const start = parseDay(first);
  const end = parseDay(last);
  const monday = start - weekdayOf(start) * DAY_MS;
  const cells = [];
  for (let ms = start; ms <= end; ms += DAY_MS) {
    const date = new Date(ms);
    cells.push({
      date: date.toISOString().slice(0, 10),
      week: Math.floor((ms - monday) / (7 * DAY_MS)),
      weekday: weekdayOf(ms),
      month: date.getUTCMonth() + 1,
      dayOfMonth: date.getUTCDate(),
    });
  }
  return cells;
}

// container の中身を描き直す。days は履歴のある日（date、level）。describe(day) は読み上げの文。
// 履歴のある日だけをボタンにする
function drawCalendar(container, { first, last, days }, describe) {
  const cells = calendarCells(first, last);
  const byDate = new Map(days.map((day) => [day.date, day]));
  const nodes = [];
  const place = (node, column, row) => {
    node.style.gridColumn = column;
    node.style.gridRow = String(row);
    nodes.push(node);
  };
  for (const weekday of CALENDAR_ROW_LABELS) {
    const label = document.createElement("span");
    label.className = "cal-label";
    label.textContent = CALENDAR_WEEKDAYS[weekday];
    place(label, "1", weekday + 2);
  }
  // 最初の月が短いときは、その名前を省く（次の月と重なるため）
  const months = cells.filter((cell, i) => i === 0 || cell.dayOfMonth === 1);
  if (months.length > 1 && months[1].week - months[0].week < CALENDAR_MONTH_GAP) months.shift();
  for (const cell of months) {
    const label = document.createElement("span");
    label.className = "cal-label cal-month";
    label.textContent = `${cell.month}月`;
    place(label, `${cell.week + 2} / span ${CALENDAR_MONTH_GAP}`, 1);
  }
  for (const cell of cells) {
    const day = byDate.get(cell.date);
    const node = document.createElement(day ? "button" : "span");
    node.className = "cal-day";
    if (day) {
      node.type = "button";
      node.dataset.date = day.date;
      node.dataset.level = String(day.level);
      node.tabIndex = -1;
      node.setAttribute("aria-label", describe(day));
    }
    place(node, String(cell.week + 2), cell.weekday + 2);
  }
  const weeks = cells.length ? cells[cells.length - 1].week + 1 : 0;
  container.style.setProperty("--weeks", String(weeks));
  container.replaceChildren(...nodes);
}

// 矢印キーで移る先の番号（days は履歴のある日。古い順）。↑ ↓ は前後の日、← → は前後の週のいちばん近い曜日の日。
// 動けなければ今のまま、ほかのキーなら null
function calendarStep(days, index, key) {
  if (key === "Home") return 0;
  if (key === "End") return days.length - 1;
  if (key === "ArrowUp") return Math.max(0, index - 1);
  if (key === "ArrowDown") return Math.min(days.length - 1, index + 1);
  if (key !== "ArrowLeft" && key !== "ArrowRight") return null;
  const position = (day) => {
    const ms = parseDay(day.date);
    const weekday = weekdayOf(ms);
    return { week: ms / DAY_MS - weekday, weekday };
  };
  const step = key === "ArrowLeft" ? -1 : 1;
  const here = position(days[index]);
  let best = index;
  let bestWeek = null;
  let bestDistance = Infinity;
  for (let i = index + step; i >= 0 && i < days.length; i += step) {
    const { week, weekday } = position(days[i]);
    if (week === here.week) continue;
    if (bestWeek !== null && week !== bestWeek) break;
    bestWeek = week;
    const distance = Math.abs(weekday - here.weekday);
    if (distance < bestDistance) {
      best = i;
      bestDistance = distance;
    }
  }
  return best;
}
