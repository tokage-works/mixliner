// 履歴の帯。次の曲が始まるか、曲が終わるまでを横 1 行に並べる。
// 選択と書き出しは app.js が担当する。曲ごとの要素は作らず、1 枚の canvas に描く。
"use strict";

const TRACK_BREAK_SEC = 30;
// 10 分以上の間隔は、曲長不明のときの推定から外す。帯の空白を詰めるのも 10 分以上だけ。
const TIMELINE_LONG_GAP_SEC = 600;
const TIMELINE_DEFAULT_SEC = 180;
const TIMELINE_GAP_MAX_SEC = 1200;
const TIMELINE_GAP_SHARE = 0.25;
const TIMELINE_STEPS = [60, 300, 600, 900, 1800, 3600, 7200, 14400];
const TIMELINE_LABEL_WIDTH = 64;
const TIMELINE_DAY_SEC = 86400;
const TIMELINE_BAR = { top: 3, height: 17, text: 34 };
const US_PER_SEC = 1_000_000;

// gapSec は元の 2 時刻の差をマイクロ秒まで持つ。開始時刻を個別にミリ秒に丸めると、
// 設定とちょうど同じ空きが境界をまたぐことがあるので、判定には整数の差を使う。
function micros(seconds) {
  return Math.round(seconds * US_PER_SEC);
}

function hasLength(track) {
  const length = micros(track.lengthSec);
  return Number.isSafeInteger(length) && length > 0;
}

// 表の線は直前の曲の終了予定から判定する。「間隔」の表示値は開始から開始までのまま。
function trackBreak(previous, track) {
  if (track.gapSec == null) return false;
  const threshold = hasLength(previous) ? micros(previous.lengthSec) + micros(TRACK_BREAK_SEC) : micros(TIMELINE_LONG_GAP_SEC);
  return micros(track.gapSec) >= threshold;
}

// 間隔を超える曲は、次の曲の開始までで切る。最後の曲だけは曲長をそのまま使う。
function timelineBars(tracks) {
  const intervals = tracks.map((track, i) => {
    const next = tracks[i + 1];
    return next ? Math.max(0, micros(next.gapSec ?? (next.startMs - track.startMs) / 1000)) : Infinity;
  });
  let start = 0;
  let typical;
  return tracks.map((track, i) => {
    if (i) start += intervals[i - 1];
    const interval = intervals[i];
    let duration = interval;
    if (hasLength(track)) {
      duration = Math.min(micros(track.lengthSec), interval);
    } else if (interval >= micros(TIMELINE_LONG_GAP_SEC)) {
      if (typical === undefined) {
        const short = intervals.filter((gap) => gap > 0 && gap < micros(TIMELINE_LONG_GAP_SEC));
        short.sort((a, b) => a - b);
        typical = short[Math.floor(short.length / 2)] ?? micros(TIMELINE_DEFAULT_SEC);
      }
      duration = typical;
    }
    return { start, duration, touchesNext: duration === interval };
  });
}

// 帯が表す再生時間を選んだ曲だけ足す。空白の表示幅や 0:00 の指定には依存しない。
function selectedPlaySeconds(tracks, bars, selected) {
  const spans = bars.length === tracks.length ? bars : timelineBars(tracks);
  let total = 0;
  for (let i = 0; i < spans.length; i++) {
    if (selected.has(tracks[i].id)) total += spans[i].duration;
  }
  return total / US_PER_SEC;
}

// 帯の長さと一括選択の範囲を分けて計算する。再生時間設定以内の空きも曲の長さには含めない。
function timelineLayout(tracks, width, playedSec = 0) {
  if (!tracks.length || width <= 0) return { bars: [], groups: [], ticks: [] };
  const bars = timelineBars(tracks);
  const groups = [];
  for (const [index, bar] of bars.entries()) {
    const { start, duration } = bar;
    const end = start + duration;
    let group = groups.at(-1);
    if (!group || start - group.end > micros(playedSec)) {
      const gap = group ? Math.min((start - group.end) / US_PER_SEC, TIMELINE_GAP_MAX_SEC) : 0;
      group = { first: index, last: index, start, end, gap };
      groups.push(group);
    }
    group.last = index;
    group.end = end;
  }

  // 1 分の空きは 1 分の曲と同じ幅。日をまたぐ一覧などで曲がつぶれないよう、長い空白だけを縮める。
  let duration = 0;
  let blanks = 0;
  for (const group of groups) {
    duration += (group.end - group.start) / US_PER_SEC;
    if (group.gap >= TIMELINE_LONG_GAP_SEC) blanks += group.gap;
    else duration += group.gap;
  }
  const blankMax = (duration * TIMELINE_GAP_SHARE) / (1 - TIMELINE_GAP_SHARE);
  const squeeze = blanks > blankMax ? blankMax / blanks : 1;
  const scale = width / (duration + blanks * squeeze);
  let x = 0;
  for (const group of groups) {
    x += group.gap * scale * (group.gap >= TIMELINE_LONG_GAP_SEC ? squeeze : 1);
    group.x = x;
    group.w = ((group.end - group.start) / US_PER_SEC) * scale;
    for (let i = group.first; i <= group.last; i++) {
      const bar = bars[i];
      bar.first = group.first;
      bar.last = group.last;
      bar.x = x + ((bar.start - group.start) / US_PER_SEC) * scale;
      bar.w = (bar.duration / US_PER_SEC) * scale;
    }
    x += group.w;
  }
  return { bars, groups, ticks: timelineTicks(tracks, bars, groups, scale) };
}

// 目盛りは曲ごとに置くと重複するので、つながった区間ごとに置く。
function timelineTicks(tracks, bars, groups, scale) {
  if (groups.at(-1).end >= micros(TIMELINE_DAY_SEC)) {
    return tracks.flatMap((track, i) => {
      if (i > 0 && track.date === tracks[i - 1].date) return [];
      const [, month, day] = track.date.split("-").map(Number);
      return [{ x: bars[i].x, text: `${month}/${day}` }];
    });
  }
  const step = TIMELINE_STEPS.find((sec) => sec * scale >= TIMELINE_LABEL_WIDTH) ?? TIMELINE_STEPS.at(-1);
  return groups.flatMap((group) => {
    const track = tracks[group.first];
    const [h, m, s] = track.clock.split(":").map(Number);
    const start = h * 3600 + m * 60 + s + ((track.startMs % 1000) + 1000) % 1000 / 1000;
    const end = start + (group.end - group.start) / US_PER_SEC;
    const ticks = [];
    for (let at = Math.ceil(start / step) * step; at < end; at += step) {
      const minutes = Math.floor((at % TIMELINE_DAY_SEC) / 60);
      const text = `${String(Math.floor(minutes / 60)).padStart(2, "0")}:${String(minutes % 60).padStart(2, "0")}`;
      ticks.push({ x: group.x + (at - start) * scale, text });
    }
    return ticks;
  });
}

// 同じ区間の短い空きは手前の曲として扱う。別の区間までの空白では選ばない。
function timelineHit(bars, x) {
  const i = bars.findLastIndex((bar) => bar.x <= x);
  if (i < 0) return -1;
  const bar = bars[i];
  return i < bar.last || x < bar.x + bar.w ? i : -1;
}

// view: { selected(index), base }。色と書体は canvas の CSS（styles.css の変数）から取る
function drawTimeline(canvas, layout, view) {
  const width = canvas.clientWidth;
  const height = canvas.clientHeight;
  const ratio = window.devicePixelRatio || 1;
  canvas.width = Math.round(width * ratio);
  canvas.height = Math.round(height * ratio);
  const context = canvas.getContext("2d");
  context.scale(ratio, ratio);
  const style = getComputedStyle(canvas);
  const color = (name) => style.getPropertyValue(name).trim();
  const wave = color("--wave");
  const accent = color("--accent");
  const { top, height: barHeight, text: textY } = TIMELINE_BAR;

  // 再生時間設定以内の短い空きだけ細い線でつなぐ。隣り合う曲には細い境目を残す。
  context.fillStyle = wave;
  for (const group of layout.groups) context.fillRect(group.x, top + Math.floor(barHeight / 2), group.w, 1);
  layout.bars.forEach((bar, index) => {
    if (bar.w <= 0) return;
    const seam = bar.w >= 4 && bar.touchesNext ? 1 : 0;
    context.fillStyle = view.selected(index) ? accent : wave;
    const w = Math.max(1 / ratio, bar.w - seam);
    context.beginPath();
    context.roundRect(bar.x, top, w, barHeight, Math.min(2, w / 2));
    context.fill();
  });

  const base = layout.bars[view.base];
  if (base) {
    context.fillStyle = color("--cue");
    context.fillRect(Math.max(0, base.x - 1), 0, 2, barHeight + top * 2);
  }

  context.fillStyle = color("--muted");
  context.font = `12px ${style.fontFamily}`;
  context.textBaseline = "alphabetic";
  let right = -Infinity;
  for (const tick of layout.ticks) {
    const textWidth = context.measureText(tick.text).width;
    const left = Math.min(width - textWidth, Math.max(0, tick.x - textWidth / 2));
    // 前の文字に重なるものは書かない
    if (left < right + 8) continue;
    context.fillText(tick.text, left, textY);
    right = left + textWidth;
  }
}
