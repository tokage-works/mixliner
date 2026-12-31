// Rewind「夜明けまで」。集計は Rust で行い、プレビューと PNG を同じ座標系で描く。
"use strict";
const RewindArt = (() => {
  // すべて原寸で描く。プレビューの拡大縮小は CSS で行う。
  const W = 1080,
    H = 1620,
    PI = Math.PI,
    tau = PI * 2;
  const grotesk = 'Bahnschrift,"Arial Narrow",Arial,"Yu Gothic UI",sans-serif';
  const sans = '"Segoe UI","Yu Gothic UI",sans-serif';
  const mono = 'Consolas,"Courier New","BIZ UDGothic",monospace';
  const jp = '"Yu Gothic UI","BIZ UDPGothic",Meiryo,sans-serif';
  const serif = 'Georgia,"Times New Roman","Yu Mincho",serif';
  const mincho = '"Yu Mincho","BIZ UDMincho","Times New Roman",serif';
  const heavy = '"Arial Black",Impact,"Arial",sans-serif';
  const two = (n) => String(n).padStart(2, "0");
  const hours = (d) => [Math.floor(d.mins / 60), two(d.mins % 60)];
  const lerp = (a, b, t) => a * (1 - t) + b * t;
  function random(seed) {
    let n = seed | 0;
    return () => {
      n = (Math.imul(n, 1664525) + 1013904223) | 0;
      return (n >>> 0) / 4294967296;
    };
  }
  function surface(w = W, h = H) {
    const el = document.createElement("canvas");
    el.width = Math.ceil(w);
    el.height = Math.ceil(h);
    return el.getContext("2d");
  }
  function grad(c, x, y, xx, yy, stops) {
    const g = c.createLinearGradient(x, y, xx, yy);
    for (const [pos, col] of stops) g.addColorStop(pos, col);
    return g;
  }
  function glow(c, x, y, r, col, a = 1, ratio = 1) {
    const g = c.createRadialGradient(0, 0, 0, 0, 0, r);
    g.addColorStop(0, col);
    g.addColorStop(1, "transparent");
    c.save();
    c.globalAlpha *= a;
    c.translate(x, y);
    c.scale(1, ratio);
    rect(c, -r, -r, r * 2, r * 2, g);
    c.restore();
  }
  function rect(c, x, y, w, h, col, r = 0) {
    c.fillStyle = col;
    if (r > 0) {
      c.beginPath();
      c.roundRect(x, y, w, h, r);
      c.fill();
    } else c.fillRect(x, y, w, h);
  }
  function dot(c, x, y, r, col) {
    c.beginPath();
    c.arc(x, y, r, 0, tau);
    c.fillStyle = col;
    c.fill();
  }
  function stroke(c, pts, col, th = 1, close = false) {
    c.beginPath();
    c.moveTo(...pts[0]);
    for (let i = 1; i < pts.length; i++) c.lineTo(...pts[i]);
    if (close) c.closePath();
    c.strokeStyle = col;
    c.lineWidth = th;
    c.stroke();
  }
  function poly(c, pts, col) {
    c.beginPath();
    c.moveTo(...pts[0]);
    for (let i = 1; i < pts.length; i++) c.lineTo(...pts[i]);
    c.fillStyle = col;
    c.closePath();
    c.fill();
  }
  function face(c, sz, f = grotesk, weight = 500, space = 0) {
    c.font = weight + " " + sz + "px " + f;
    c.textAlign = "left";
    c.textBaseline = "alphabetic";
    c.letterSpacing = space + "px";
  }
  function text(c, txt, x, y, sz, col, opts = {}) {
    if (txt == null || txt === "") return;
    const { font = grotesk, weight = 500, space = 0, align = "left", max = Infinity } = opts;
    face(c, sz, font, weight, space);
    c.fillStyle = col;
    const m = c.measureText(txt),
      k = Math.min(1, max / Math.max(1, m.width));
    const offset = align === "right" ? -m.width : align === "center" ? -m.width / 2 : 0;
    c.save();
    c.translate(x, y);
    c.scale(k, 1);
    c.fillText(txt, offset, (m.actualBoundingBoxAscent - m.actualBoundingBoxDescent) / 2);
    c.restore();
  }
  // 文字のインクの範囲を指定の枠に合わせる。数字の高さは書体が変わっても同じ。
  function ink(c, txt, x, y, w, h, col, font = heavy, weight = 900, space = -8) {
    face(c, 240, font, weight, space);
    const m = c.measureText(txt),
      ww = m.actualBoundingBoxLeft + m.actualBoundingBoxRight,
      hh = m.actualBoundingBoxAscent + m.actualBoundingBoxDescent;
    if (ww <= 0 || hh <= 0) return;
    c.save();
    c.translate(x, y);
    c.scale(w / ww, h / hh);
    c.fillStyle = col;
    c.fillText(txt, m.actualBoundingBoxLeft, m.actualBoundingBoxAscent);
    c.restore();
  }
  function rewindMark(c, x, y, w, col) {
    for (const off of [0, 0.52]) {
      const left = x + w * off;
      poly(
        c,
        [
          [left, y],
          [left + w * 0.46, y - w * 0.3],
          [left + w * 0.46, y + w * 0.3],
        ],
        col,
      );
    }
  }
  function sparkle(c, x, y, w, col, h = w) {
    c.save();
    c.translate(x, y);
    c.scale(w, h);
    c.beginPath();
    c.moveTo(0, -1);
    for (let i = 0; i < 4; i++) {
      c.bezierCurveTo(0.06, -0.12, 0.1, -0.06, 1, 0);
      c.rotate(PI / 2);
    }
    c.closePath();
    c.fillStyle = col;
    c.fill();
    c.restore();
  }
  let paperPattern;
  function grain(c, amount = 0.11, op = "overlay") {
    if (!paperPattern) {
      const pic = surface(397, 397),
        p = pic.createImageData(397, 397),
        rng = random(1234);
      for (let i = 0; i < p.data.length; i += 4) {
        const n = rng() * 256;
        p.data[i] = p.data[i + 1] = p.data[i + 2] = n;
        p.data[i + 3] = 255;
      }
      pic.putImageData(p, 0, 0);
      paperPattern = pic.canvas;
    }
    c.save();
    c.globalAlpha = amount;
    c.globalCompositeOperation = op;
    rect(c, 0, 0, c.canvas.width, c.canvas.height, c.createPattern(paperPattern, "repeat"));
    c.restore();
  }
  // 暦年と直近 1 年のどちらも、起点から半年ずつに分ける。
  // 日付は表示の時刻帯で決定済み。UTC を使って端末の時刻帯や夏時間の影響を避ける。
  const dayMs = 86400000;
  function dateCells(d) {
    const first = Date.parse(d.first),
      end = Date.parse(d.end) + dayMs;
    const mid = new Date(first);
    mid.setUTCMonth(mid.getUTCMonth() + 6);
    const cells = [];
    for (const [half, from, to] of [
      [0, first, +mid],
      [1, +mid, end],
    ]) {
      const start = from - ((new Date(from).getUTCDay() + 6) % 7) * dayMs;
      for (let t = from; t < to; t += dayMs) {
        const date = new Date(t),
          str = date.toISOString().slice(0, 10),
          ix = (t - start) / dayMs;
        const label = date.getUTCDate() === 1 || (t === from && date.getUTCDate() < 16);
        cells.push({
          half,
          week: Math.floor(ix / 7),
          row: ix % 7,
          month: label ? date.getUTCMonth() + 1 : 0,
          level: d.days[str] || 0,
          future: str > d.last,
        });
      }
    }
    return cells;
  }
  // 期間の先頭から7日ずつ。最後の週には端数の日も含む。横に13週ずつ4段。
  function weekly(d) {
    return d.unit === "week";
  }
  function weekHeat(c, d, x, y, w, h, style) {
    const { cols, label, draw, font = grotesk } = style;
    const short = h < 260,
      dx = w / 13,
      dy = h / 4;
    const size = Math.min(dx * 0.94, dy * (short ? 0.57 : 0.7));
    for (const [i, level] of d.weeks.entries()) {
      const k = i % 13,
        row = Math.floor(i / 13),
        top = y + dy * row;
      const cx = x + dx * (k + 0.5),
        cy = top + dy * 0.62;
      const from = new Date(Date.parse(d.first) + i * 7 * dayMs);
      const until = new Date(+from + 6 * dayMs);
      const monthStart = from.getUTCDate() === 1 || from.getUTCMonth() !== until.getUTCMonth();
      if (d.recent ? monthStart || (i === 0 && from.getUTCDate() < 16) : [0, 4, 8].includes(k)) {
        const when = d.recent ? until.getUTCMonth() + 1 : row * 3 + [0, 4, 8].indexOf(k) + 1;
        text(c, two(when), cx, top + dy * 0.114, short ? 18 : Math.min(27, dy * 0.26), label, {
          font,
          align: "center",
          weight: 650,
        });
      }
      if (from.toISOString().slice(0, 10) <= d.last) draw(c, cx, cy, size, level, cols[level]);
    }
  }
  function heat(c, d, x, y, w, h, style) {
    if (weekly(d)) return weekHeat(c, d, x, y, w, h, style);
    const { cols, label, draw, font = grotesk, week = true } = style;
    const cells = dateCells(d),
      pad = week ? 44 : 0,
      l = 30,
      gap = Math.min(h * 0.057, 28);
    const bh = (h - gap) / 2,
      dx = (w - pad) / Math.max(27, ...cells.map((cell) => cell.week + 1)),
      dy = (bh - l) / 7,
      sz = Math.min(dx, dy);
    for (const loc of cells) {
      const xx = x + pad + (loc.week + 0.5) * dx,
        yy = y + (bh + gap) * loc.half;
      const cy = yy + l + dy * (loc.row + 0.5);
      if (loc.month) text(c, two(loc.month), xx, yy + 10, 26, label, { font, weight: 600, align: "center" });
      if (loc.future) continue;
      draw(c, xx, cy, sz, loc.level, cols[loc.level], loc);
    }
    if (week)
      for (let half = 0; half < 2; half++)
        for (const [i, s] of [
          [0, "月"],
          [3, "木"],
          [6, "日"],
        ]) {
          text(c, s, x + 13, y + (bh + gap) * half + l + dy * (i + 0.5), Math.min(23, dy * 0.94), label, {
            font: jp,
            align: "center",
            weight: 600,
          });
        }
  }
  function heatKey(c, x, y, pal, txt, kind = "rect") {
    text(c, "短", x, y, 24, txt, { font: jp, weight: 600 });
    pal.slice(1).forEach((col, i) => {
      const cx = x + 50 + i * 32;
      if (kind === "round") dot(c, cx, y, 11, col);
      else rect(c, cx - 11, y - 10, 22, 21, col, 2);
    });
    text(c, "長", x + 175, y, 24, txt, { font: jp, weight: 600 });
  }
  // BPM の境界と凡例には、同じ集計で求めた区切りを使う。キーは A と B を合算。
  function chart(c, d, x, y, w, h, s) {
    const { label, font = grotesk, colors, point, guide, axisSize = 28 } = s;
    const dx = (w - 97) / 12,
      dy = (h - 52) / 9;
    const r = Math.min(dx, dy) / 2;
    for (let i = 0; i < 9; i++) {
      const cy = y + (i + 0.5) * dy;
      text(c, d.axes[i], x + 79, cy, axisSize, label, { font, weight: 600, align: "right", max: 81 });
      if (guide) rect(c, x + 97, cy - 0.6, w - 97, 1.2, guide);
      for (let j = 0; j < 12; j++) {
        const cx = x + 97 + (j + 0.5) * dx,
          n = d.matrix[i][j];
        const bin = d.cuts.filter((lo) => n >= lo).length;
        const level = bin ? (bin - 1) / Math.max(d.cuts.length - 1, 1) : 0;
        const col = bin ? colors[Math.round(level * (colors.length - 1))] : s.empty;
        point(c, cx, cy, n ? r * (0.44 + level * 0.47) : r * 0.12, col, n, level, i, j);
        if (i === 8) text(c, j + 1, cx, y + h - 19, axisSize, label, { font, align: "center", weight: 600 });
      }
    }
    text(c, "KEY", x + 79, y + h - 19, axisSize, label, { align: "right", font, weight: 700 });
  }
  function keyLegend(c, d, x, y, w, s) {
    const count = d.cuts.length;
    const step = Math.min(190, w / count);
    const first = x + (w - count * step) / 2;
    d.cuts.forEach((n, i) => {
      const next = d.cuts[i + 1],
        level = i / (count - 1 || 1);
      const a = next ? (next === n + 1 ? String(n) : n + "–" + (next - 1)) : n + "+";
      const col = s.colors[Math.round(level * (s.colors.length - 1))];
      const xx = first + step * i;
      s.point(c, xx + 25, y, 9 + 10 * level, col, n, level, -1, i);
      text(c, a + " 曲", xx + 56, y, 27, s.label, { font: jp, weight: 600, max: step - 62 });
    });
  }
  // 同じ行の文字を年の輪郭の内側と外側で色を変えて描く。どちらにも実際の曲名を使う。
  function titleYear(c, d, x, y, w, h, s) {
    const {
      fill,
      inside,
      outside,
      rows = 24,
      font = grotesk,
      figures = heavy,
      weight = 900,
      gap = 23,
      sep = "  /  ",
      margin = 15,
      spacing = -12,
    } = s;
    const glyph = surface(w, h);
    const rh = (h - gap - 2 * margin) / 2;
    ink(glyph, d.yr.slice(0, 2), margin, margin, w - 2 * margin, rh, fill, figures, weight, spacing);
    ink(glyph, d.yr.slice(2), margin, margin + gap + rh, w - 2 * margin, rh, fill, figures, weight, spacing);
    glyph.globalCompositeOperation = "source-atop";
    const step = h / rows,
      size = step * 0.79;
    face(c, size, font, 600);
    face(glyph, size, font, 600);
    let pos = 0;
    for (let i = 0; i < rows; i++) {
      let line = d.titles[pos++ % d.titles.length];
      for (let n = 0; n < 26; n++) {
        const next = line + sep + d.titles[pos % d.titles.length];
        if (c.measureText(next).width > w * 1.12 && c.measureText(line).width > w * 0.73) break;
        line = next;
        pos++;
      }
      const m = c.measureText(line);
      const k = (w - 3) / Math.max(1, m.width);
      const base = i * step + (step + m.actualBoundingBoxAscent - m.actualBoundingBoxDescent) * 0.5;
      for (const [ctx, left, top, color] of [
        [c, x, y, outside],
        [glyph, 0, 0, inside],
      ]) {
        ctx.save();
        ctx.translate(left + 1, top + base);
        ctx.scale(k, 1);
        ctx.fillStyle = color;
        ctx.fillText(line, 0, 0);
        ctx.restore();
      }
    }
    c.drawImage(glyph.canvas, x, y);
  }

  // 空と光の差分。雲は遠い層と手前の層で位置を分ける。建物の乱数列には影響させない。
  const timesOfDay = {
    night: { name: "夜景", about: "三日月の下、湾岸の街と橋の灯りが水面に映ります。" },
    noon: { name: "昼", about: "白い雲と青い海。湾岸の街を、昼の光が照らします。" },
    dusk: { name: "マジックアワー", about: "夕日が海に沈むころ。橙色の光が、街の向こうの薄紫へ溶けていきます。" },
  };
  const midnight = [
    [0, "020a1d", "070e28", "0b102d", "061129"],
    [480, "061733", "0c193d", "171e47", "0b1f3e"],
    [895, "092445", "112651", "1d2a54", "0f2c50"],
    [1070, "0f3356", "193565", "243564", "173b62"],
    [1162, "16466e", "214576", "2c477b", "20527c"],
    [1235, "235a84", "315889", "3a598d", "306794"],
    [1320, "347099", "4874a1", "5272a0", "4688ac"],
    [1410, "22476b", "244470", "293e68", "245176"],
  ];
  const sunlit = [
    [0, "064d96", "0a5792", "105494", "08478b"],
    [490, "0764ac", "0d689d", "1567a1", "0c508b"],
    [870, "127db9", "1976b4", "1f67a2", "14528a"],
    [1090, "3697c4", "328bc4", "2c75a3", "18628e"],
    [1170, "6ebfe3", "67afda", "68acda", "5fa5d3"],
    [1270, "afe5fa", "bce3ed", "d0f0f3", "b0dfed"],
    [1410, "a4e3f1", "c5e9f3", "bbefed", "75c8db"],
  ];
  const sunset = [
    [0, "231635", "321b4d", "22204f", "141846"],
    [450, "71345c", "572c62", "493073", "413373"],
    [880, "aa4461", "994467", "834478", "644184"],
    [1075, "c96258", "bc586a", "974e75", "70477b"],
    [1160, "fa8058", "e27575", "c9637c", "965d8f"],
    [1220, "ffb14d", "ff8e5c", "f88984", "dc7e90"],
    [1320, "fff0a0", "ffbb74", "fb9e88", "ffafae"],
    [1410, "f2845c", "f67977", "e57c9a", "eee1db"],
  ];
  function clamp(t) {
    return Math.min(1, Math.max(0, t));
  }
  function smooth(a, b, x) {
    const t = clamp((x - a) / (b - a));
    return t * t * (3 - 2 * t);
  }
  function cloudLayer(ctx, w, day, noise) {
    const k = surface(w, 1410),
      im = k.createImageData(w, 1410),
      pixels = im.data;
    const puffs = [
      [-20, 1257, 335, 235],
      [134, 1203, 93, 87],
      [245, 1240, 192, 115],
      [490, 1287, 468, 80],
      [763, 1232, 146, 94],
      [926, 1185, 145, 127],
      [1072, 1160, 127, 251],
      [1204, 1193, 124, 145],
      [1336, 1267, 228, 113],
      [1561, 1275, 130, 60],
      [1778, 1290, 226, 109],
      [1982, 1210, 145, 118],
      [2114, 1181, 84, 199],
      [2210, 1215, 120, 136],
      [2292, 1254, 162, 91],
      [2532, 1296, 350, 104],
      [2747, 1262, 330, 62],
      [3099, 1234, 180, 143],
      [3213, 1182, 122, 231],
      [3017, 1245, 148, 94],
    ];
    const top = new Float32Array(w).fill(1420);
    for (const [cx, cy, r, h] of puffs) {
      for (let x = Math.max(0, cx - r); x < Math.min(w, cx + r); x++) {
        const t = (x - cx) / r;
        top[x] = Math.min(top[x], cy - h * Math.sqrt(1 - t * t));
      }
    }
    const initial = day ? 170 : 520;
    for (let y = initial; y < 1410; y++) {
      const isHigh = y < 880,
        fade = smooth(877, 1199, y),
        rise = smooth(1098, 1193, y);
      for (let x = 0; x < w; x++) {
        const j = (w * y + x) * 4;
        const wind = day ? y + x * 0.09 + Math.sin(x / 185) * 24 : y + Math.sin(x / 274) * 13 + x * 0.045;
        const f =
          noise(x / 346, wind / 114) +
          0.48 * noise(x / 178, wind / 42) +
          0.3 * noise(x / 76, wind / 23) +
          0.13 * noise(x / 38, wind / 7);
        if (!day) {
          const z = f + 0.14 * noise(x / 41, wind / 4);
          const q = smooth(1.1, 1.32, z),
            flame = smooth(0.84, 1.19, z) * (1 - q);
          const a = 0.13 + 0.78 * rise;
          pixels[j] = 255 - q * 198;
          pixels[j + 1] = 113 - q * 83;
          pixels[j + 2] = 92 + q * 38;
          pixels[j + 3] = Math.round(255 * (0.25 + fade * 0.65) * (0.96 * flame * a + 0.62 * q));
          continue;
        }
        let strength = 0.18 * smooth(0.96, 1.46, f);
        let shade = 0;
        if (!isHigh) {
          const ridge = noise(x / 87, y / 69 + 16) - 0.48;
          const detail = noise(x / 28 + 8, y / 26) - 0.5;
          const fine = noise(x / 10, y / 9) - 0.5;
          const edge = top[x] + ridge * 85 + detail * 39 + fine * 21 + 6 * noise(x / 2.4, y / 2.4);
          const distance = y - edge;
          const puff = smooth(-7, 11, distance);
          const upper = 1 - smooth(0, 34, distance);
          shade = clamp((0.36 - detail * 0.44 + ridge * 0.65 - fine * 0.16 - upper * 0.56) * puff);
          strength = Math.max(strength, puff * (0.12 + 0.15 * fade + 0.73 * rise));
        }
        pixels[j] = 255 - shade * 99;
        pixels[j + 1] = 255 - shade * 53;
        pixels[j + 2] = 251 - shade * 10;
        pixels[j + 3] = Math.round(255 * strength);
      }
    }
    k.putImageData(im, 0, 0);
    ctx.drawImage(k.canvas, 0, 0);
  }
  function daylight(ctx) {
    for (const [x, y, x2, y2] of [
      [602, 441, 945, 179],
      [2820, 137, 3095, 0],
    ]) {
      stroke(
        ctx,
        [
          [x, y],
          [x2, y2],
        ],
        grad(ctx, x, y, x2, y2, [
          [0, "#faffff00"],
          [1, "#fcfbecae"],
        ]),
        3.2,
      );
      stroke(
        ctx,
        [
          [x, y + 4],
          [x2, y2 + 4],
        ],
        grad(ctx, x, y, x2, y2, [
          [0, "#faffff00"],
          [1, "#fcfbec73"],
        ]),
        1.5,
      );
    }
    ctx.save();
    ctx.translate(952, 176);
    ctx.rotate(-0.62);
    poly(
      ctx,
      [
        [11, 0],
        [-2, -3],
        [-7, -15],
        [-11, -15],
        [-8, -2],
        [-16, -3],
        [-21, -9],
        [-23, -8],
        [-20, 0],
        [-23, 7],
        [-20, 7],
        [-16, 2],
        [-8, 2],
        [-11, 16],
        [-7, 16],
        [-2, 3],
      ],
      "#fffdee",
    );
    ctx.restore();
  }
  function magicSun(c) {
    const x = 491,
      y = 1210;
    c.save();
    c.globalCompositeOperation = "screen";
    glow(c, x, y, 775, "#ff7518", 0.68, 0.32);
    glow(c, x, y, 234, "#ff9334", 0.94, 0.71);
    c.restore();
    dot(c, x, y, 65, "#fff5bc");
    const r = random(550);
    for (let i = 0; i < 22; i++)
      rect(c, x - 248 + r() * 390, y - 12 + r() * 85, 36 + r() * 207, 1 + r() * 5, "#ffad5196");
    const g = grad(c, x - 322, y, x + 275, y, [
      [0, "#fa665200"],
      [0.6, "#f4665399"],
      [1, "#fc765900"],
    ]);
    rect(c, x - 355, y + 41, 630, 8, g);
    for (const [u, v] of [
      [1203, 246],
      [2145, 857],
      [2518, 87],
      [2218, 504],
      [2794, 191],
    ]) {
      sparkle(c, u, v, 4, "#fff1cd", 8);
      glow(c, u, v, 18, "#ffdfb5", 0.4);
    }
  }
  function lightSea(c, w, horizon, day) {
    const rng = random(1300);
    const base = grad(
      c,
      0,
      horizon,
      0,
      H,
      day
        ? [
            [0, "#1980aa"],
            [0.25, "#19608c"],
            [0.76, "#0d3659"],
            [1, "#082e4d"],
          ]
        : [
            [0, "#553457"],
            [0.28, "#422752"],
            [0.8, "#19162e"],
            [1, "#141633"],
          ],
    );
    rect(c, 0, horizon, w, H - horizon, base);
    for (let j = 0; j < 6200; j++) {
      const x = rng() * w,
        y = rng() * 253,
        k = rng();
      c.globalAlpha = rng() ** 2 * 0.66 * (1 - y / 263);
      const col = day ? (k < 0.65 ? "#0b3b7e" : "#54ddf3") : k < 0.63 ? "#2d1646" : "#ff8a80";
      rect(c, x, horizon + y, 2 + 32 * rng(), 0.5 + 1.5 * rng(), col);
    }
    for (let j = 0; j < 42; j++) {
      const x = rng() * w,
        level = rng();
      for (let k = 0; k < 40; k++) {
        const t = rng() ** 1.5,
          y = t * (55 + level * 70);
        c.globalAlpha = (1 - t) * rng() * 0.45;
        rect(
          c,
          x + (rng() - 0.55) * (11 + y * 0.38),
          horizon + y,
          rng() * 25,
          1 + 1.5 * rng(),
          day ? "#cbf5ff" : "#ff976e",
        );
      }
    }
    c.globalAlpha = 1;
    if (!day) {
      glow(c, 504, 1397, 380, "#ff764b", 0.69, 0.26);
      for (let j = 0; j < 320; j++) {
        const t = rng() ** 2,
          y = horizon + t * 229;
        const x = 491 + (rng() + rng() - 1) * (85 + t * 60);
        c.globalAlpha = rng() * (1 - t);
        rect(c, x, y, rng() * 37 + 2, rng() * 2 + 1, rng() > 0.18 ? "#ffd082" : "#ff7655");
      }
      c.globalAlpha = 1;
      for (let j = 0; j < 23; j++) {
        const x = rng() * w,
          y = horizon - 6 - rng() * 12;
        glow(c, x, y, 20, "#ffac51", 0.69);
        sparkle(c, x, y, 6, "#ffcf92", 8);
      }
    } else {
      for (let j = 0; j < 135; j++) {
        const x = rng() * w,
          y = horizon + rng() * 96,
          r = 1 + rng() ** 3 * 5;
        sparkle(c, x, y, r, "#cceffb", r * 1.3);
      }
      for (const [x, y, s] of [
        [907, 1420, 1.1],
        [985, 1411, 0.69],
        [2379, 1392, 0.67],
        [2750, 1433, 1.2],
      ]) {
        c.save();
        c.translate(x, y);
        c.scale(s, s);
        poly(
          c,
          [
            [-17, 1],
            [0, -46],
            [0, 0],
          ],
          "#fffdf6",
        );
        poly(
          c,
          [
            [4, -43],
            [16, -2],
            [4, 0],
          ],
          "#f6bc7b",
        );
        rect(c, 1, -52, 1.6, 55, "#18425e");
        poly(
          c,
          [
            [-26, 3],
            [22, 3],
            [17, 10],
            [-16, 10],
          ],
          "#d3eaf5",
        );
        rect(c, -18, 10, 42, 2, "#0a4f77");
        c.restore();
      }
    }
    for (const [x, y, r] of [
      [687, 1168, 9],
      [702, 1156, 12],
      [748, 1177, 8],
      [2661, 1210, 13],
      [2694, 1201, 9],
      [2653, 1191, 6],
    ]) {
      c.beginPath();
      c.moveTo(x - r, y - r * 0.44);
      c.quadraticCurveTo(x - r * 0.29, y - r * 0.5, x, y);
      c.quadraticCurveTo(x + r * 0.26, y - r * 0.8, x + r, y - r * 0.8);
      c.strokeStyle = day ? "#165380" : "#4e2846";
      c.lineWidth = 1.8;
      c.stroke();
    }
    rect(
      c,
      0,
      horizon,
      w,
      H - horizon,
      grad(c, 0, horizon, 0, H, [
        [0, "#10112800"],
        [0.28, "#10112800"],
        [0.55, day ? "#09172a76" : "#10112847"],
        [1, "#09152b42"],
      ]),
    );
  }

  // 同じ湾岸の景色を 3 枚続きで一度だけ描く。乱数の種を固定し、拡大や保存で配置がずれないようにする。
  const bays = new Map();
  function bayPanorama(scene = "night") {
    if (bays.has(scene)) return bays.get(scene);
    const day = scene === "noon",
      magic = scene === "dusk";
    const w = 3 * W,
      ctx = surface(w, H),
      rng = random(120110);
    const col = (v) => [parseInt(v.slice(0, 2), 16), parseInt(v.slice(2, 4), 16), parseInt(v.slice(4, 6), 16)];
    const levels = (day ? sunlit : magic ? sunset : midnight).map(([y, ...colors]) => [y, colors.map(col)]);
    // 雲の濃淡を補間した乱数で作り、縁の幅が広い所だけを照らす。
    const field = Float32Array.from({ length: 256 * 256 }, rng);
    function noise(x, y) {
      const a = x | 0,
        b = y | 0,
        xx = x - a,
        yy = y - b;
      const t = xx * xx * (3 - 2 * xx),
        u = yy * yy * (3 - 2 * yy);
      const lt = a & 255,
        rt = (a + 1) & 255,
        up = (b & 255) * 256,
        dn = ((b + 1) & 255) * 256;
      return lerp(lerp(field[lt + up], field[rt + up], t), lerp(field[lt + dn], field[rt + dn], t), u);
    }
    const sky = ctx.createImageData(w, 1410);
    let band = 0;
    for (let y = 0; y < 1410; y++) {
      if (y >= levels[band + 1][0]) band++;
      const [sy, a] = levels[band],
        [ey, b] = levels[band + 1],
        v = (y - sy) / (ey - sy);
      const colors = a.map((col, i) => col.map((n, j) => lerp(n, b[i][j], v)));
      const alpha = Math.max(0.04, Math.min(1, (y - 840) / 330));
      for (let x = 0; x < w; x++) {
        const rr = x / W,
          i = rr | 0,
          dx = rr - i,
          p = (y * w + x) * 4;
        let mist = 0;
        if (y > 770 && !day) {
          const wind = y + Math.sin(x * 0.005) * 17 + Math.sin(x * 0.026 + y * 0.01) * 3;
          const n =
            noise(x / 316 + 2, wind / 65) +
            0.55 * noise(x / 111, wind / 21 + 37) +
            0.22 * noise(x / 41, wind / 7 + 58) +
            0.13 * noise(x / 13, wind / 4 + 135);
          mist = (Math.max(0, n - 1.02) * -71 + Math.max(0, Math.min(n - 0.89, 1.1 - n)) * 94) * alpha;
        }
        const trace = (rng() - 0.5) * 8;
        for (let j = 0; j < 3; j++)
          sky.data[p + j] = lerp(colors[i][j], colors[i + 1][j], dx) + trace + mist * (j === 0 ? 0.62 : 1);
        sky.data[p + 3] = 255;
      }
    }
    ctx.putImageData(sky, 0, 0);
    if (day || magic) {
      cloudLayer(ctx, w, day, noise);
      // 同じ地形にするため、夜に星を置く乱数は他の時間帯でも同じ数だけ進める。
      for (let n = 0; n < 1720 * 4; n++) rng();
      if (day) daylight(ctx);
      else magicSun(ctx);
    } else {
      ctx.save();
      ctx.globalCompositeOperation = "screen";
      // 港の上だけに街明かりのにじみを残す。
      glow(ctx, 520, 1310, 590, "#5cceff", 0.26, 0.24);
      glow(ctx, 1810, 1300, 820, "#868fff", 0.26, 0.2);
      glow(ctx, 2900, 1300, 460, "#73c4ff", 0.25, 0.22);
      for (let i = 0; i < 1720; i++) {
        const x = rng() * w,
          y = rng() * 1190;
        ctx.globalAlpha = (1 - 0.6 * (y / 1190) ** 2) * rng() * 0.74;
        dot(ctx, x, y, rng() ** 3 * 1.8 + 0.62, "#e4f7ff");
      }
      ctx.globalAlpha = 1;
      for (const [x, y] of [
        [312, 161],
        [957, 236],
        [1438, 148],
        [2067, 418],
        [2789, 113],
        [1033, 1004],
        [1753, 759],
      ]) {
        glow(ctx, x, y, 20, "#c1f6ff", 0.48);
        sparkle(ctx, x, y, 6, "#ffffea", 11);
      }
      for (const [x, y] of [
        [732, 175],
        [1198, 958],
        [2719, 192],
      ]) {
        stroke(
          ctx,
          [
            [x, y],
            [x + 196, y - 75],
          ],
          grad(ctx, x, y, x + 196, y - 75, [
            [0, "#ffeacaba"],
            [1, "#a3d9ff00"],
          ]),
          1.5,
        );
      }
      ctx.restore();
      // 3 枚目の曲名の下、橋の右側の空に細い月を置く。
      ctx.save();
      ctx.translate(2982, 1198);
      glow(ctx, 0, 0, 150, "#75c8ff", 0.18);
      glow(ctx, 0, 0, 62, "#d5f1ff", 0.2);
      ctx.rotate(0.58);
      ctx.beginPath();
      ctx.arc(0, 0, 36, -PI / 2, PI / 2);
      ctx.ellipse(0, 0, 17, 36, 0, PI / 2, -PI / 2, true);
      ctx.fillStyle = "#effbff";
      ctx.fill();
      ctx.restore();
    }
    if (day || magic) {
      // 見出しと凡例の下の空だけを落ち着かせる。港へ下がるにつれて元の明るさに戻す。
      const bottom = day ? 1250 : 1195;
      rect(
        ctx,
        0,
        0,
        w,
        bottom,
        grad(
          ctx,
          0,
          0,
          0,
          bottom,
          day
            ? [
                [0, "#08234812"],
                [0.34, "#00214745"],
                [0.76, "#06204664"],
                [0.88, "#083c6d93"],
                [0.92, "#0645778c"],
                [0.95, "#0757964b"],
                [0.977, "#1171a514"],
                [1, "#0e6f9c00"],
              ]
            : [
                [0, "#200d3216"],
                [0.66, "#270e3426"],
                [0.93, "#32103957"],
                [0.962, "#46113955"],
                [1, "#260c3700"],
              ],
        ),
      );
    }
    const horizon = 1371;
    for (let k = 0; k < 4; k++) {
      const pts = [[0, horizon]];
      for (let x = 0; x <= w; x += 3) {
        const y =
          1242 +
          27 * k +
          Math.sin(x * 0.004 + k * 2) * 17 +
          noise(x / 330, k + 45) * 55 +
          noise(x / 90, k) * 17 +
          rng() * 4;
        pts.push([x, y]);
      }
      pts.push([w, horizon]);
      poly(
        ctx,
        pts,
        (day
          ? ["#829cc476", "#8eb4cd8e", "#477eb8b3", "#4d87abde"]
          : magic
            ? ["#924e6f46", "#6025496a", "#463258a6", "#423064be"]
            : ["#25194a45", "#23224366", "#13204499", "#0a1839bf"])[k],
      );
    }
    const lights = day
      ? ["#e5f6ff", "#fffbea", "#75c2e9", "#d3e1cc", "#95ccee", "#4589a3"]
      : magic
        ? ["#ffb462", "#fa8254", "#ffd58a", "#ffac8f", "#b6a4ec", "#ffdfbf"]
        : ["#ffa76c", "#fe885c", "#ffedb0", "#b7e2fc", "#a7d0fa", "#f1f8ff"];
    const trails = [];
    for (let layer = 0; layer < 3; layer++) {
      for (let x = -12; x < w;) {
        const width = 6 + rng() * (16 + layer * 12);
        const size =
          9 +
          rng() ** 2 *
            (75 - layer * 17 + 100 * (1 - Math.min(1, Math.abs(x - 606) / 600)) + (x > 1760 && x < 2292 ? 63 : 0));
        const top = horizon - size,
          hue = (
            day
              ? ["#86abc5", "#5a879d", "#32678e"]
              : magic
                ? ["#643b61", "#302547", "#1c1b3c"]
                : ["#373259", "#172240", "#0a1631"]
          )[layer];
        rect(ctx, x, top, width, horizon - top + 2, hue);
        rect(ctx, x, top, width * 0.22, size, day ? "#f6f9ecbb" : magic ? "#ff995e68" : "#10112868");
        if (rng() > 0.6) rect(ctx, x + width * 0.4, top - 7, width * 0.4, 8, hue);
        if (rng() > 0.86) {
          const antenna = 7 + 23 * rng();
          rect(ctx, x + width * 0.6, top - antenna, 1.6, antenna, hue);
          dot(ctx, x + width * 0.6, top - antenna, 1.7, "#ff614e");
        }
        const tint = lights[Math.floor(rng() * lights.length)];
        for (let yy = top + 4; yy < horizon - 5; yy += 6)
          for (let xx = x + 4; xx < x + width - 3; xx += 5) {
            if (rng() > 0.46) continue;
            ctx.globalAlpha = 0.27 + rng() * 0.65;
            rect(ctx, xx, yy, 1.3 + 2 * rng(), 1.5 + rng(), tint);
          }
        ctx.globalAlpha = 1;
        if (rng() > 0.53) {
          const xx = x + width / 2;
          if (!day) glow(ctx, xx, horizon - 8, 26, tint, 0.38);
          dot(ctx, xx, horizon - 8, 2.4, tint);
          trails.push([xx, tint]);
        }
        x += width - 0.6;
      }
    }
    // 海沿いの塔と吊り橋。
    for (const [x, top] of [
      [763, 1160],
      [188, 1226],
      [2012, 1207],
    ]) {
      const k = 1317 - top;
      poly(
        ctx,
        [
          [x - 17, 1327],
          [x - 7, top + k * 0.57],
          [x, top + 31],
          [x + 8, top + k * 0.57],
          [x + 18, 1327],
        ],
        "#151f38",
      );
      rect(ctx, x - 1.7, top, 3.4, k, "#172440");
      for (const len of [0.05, 0.26, 0.49, 0.53, 0.74]) {
        const y = top + len * k,
          r = 1 + len * 18;
        rect(ctx, x - r, y, r * 2, 3, "#ff7656");
        glow(ctx, x, y, 25, "#ff5536", 0.28);
      }
      dot(ctx, x, top, 2.3, "#ff6255");
    }
    for (const x of [1228, 1726, 2224, 2722]) {
      rect(ctx, x - 4, 1192, 9, 185, "#132144");
      rect(ctx, x - 10, 1191, 21, 6, "#14152a");
      dot(ctx, x, 1187, 2.6, "#ff604e");
      glow(ctx, x, 1187, 17, "#ff5155", 0.53);
      if (x === 2722) break;
      const cable = [];
      for (let n = 0; n <= 498; n += 3) {
        const px = x + n,
          y = 1198 + Math.sin((n / 498) * PI) * 81;
        cable.push([px, y]);
        if (n % 18 === 0) {
          rect(ctx, px, y, 1.5, 1300 - y, "#20274fca");
          dot(ctx, px, y, 1.5, "#fffed0");
        }
      }
      stroke(ctx, cable, "#1d2853", 3);
    }
    rect(ctx, 1054, 1299, 1770, 11, "#101c3c");
    for (let x = 1054; x < 2824; x += 12) dot(ctx, x, 1298, 1.6, x % 24 === 22 ? "#e4dffe" : "#f7ba81");
    if (day || magic) lightSea(ctx, w, horizon, day);
    else finishBay(ctx, w, horizon, rng, trails);
    bays.set(scene, ctx.canvas);
    return ctx.canvas;
  }
  function finishBay(ctx, w, horizon, rng, trails) {
    // 空の下端より先にも海が続く。透けると画面のテーマが水面の色に混ざる。
    const sea = grad(ctx, 0, horizon, 0, H, [
      [0, "#102d50"],
      [0.24, "#0e2140"],
      [0.81, "#081126"],
      [1, "#060f21"],
    ]);
    rect(ctx, 0, horizon, w, H - horizon, sea);
    for (let n = 0; n < 4300; n++) {
      const y = rng() * 188,
        x = rng() * w;
      ctx.globalAlpha = (1 - y / 210) * rng() * 0.5;
      rect(ctx, x, horizon + y, 4 + 20 * rng(), 0.5 + 1.5 * rng(), rng() > 0.55 ? "#2c5990" : "#121732");
    }
    for (const [x, col] of trails) {
      const length = 40 + rng() * 112;
      for (let i = 0; i < 48; i++) {
        const t = rng() ** 2,
          y = 2 + t * length;
        ctx.globalAlpha = (1 - t) * rng() * 0.63;
        rect(
          ctx,
          x + (rng() - 0.55) * (18 + y * 0.29),
          horizon + y,
          2 + rng() * (9 + t * 23),
          0.7 + 2 * rng(),
          col,
        );
      }
    }
    ctx.globalAlpha = 1;
    for (let i = 0; i < 33; i++) {
      const x = rng() * w,
        y = horizon - 5 - rng() * 10;
      sparkle(ctx, x, y, 5 + rng() * 7, "#fff2d5", 5 + rng() * 10);
      glow(ctx, x, y, 26, "#ffad65", 0.5);
    }
  }
  const nightLights = ["#6aa1db", "#79c7ee", "#ff967a", "#ffcf8d", "#fff4c6"];
  function dawn(c, d, i) {
    const cream = "#fff5df",
      frost = "#dfedff",
      accent = "#ffce91";
    c.drawImage(bayPanorama(d.scene), i * W, 0, W, H, 0, 0, W, H);
    rewindMark(c, 70, 83, 44, accent);
    if (d.recent) {
      text(
        c,
        "REWIND   " + d.first.replaceAll("-", ".") + " – " + d.end.replaceAll("-", "."),
        137,
        84,
        32,
        cream,
        { weight: 650, space: 1, max: 565 },
      );
    } else text(c, "REWIND   " + d.yr, 137, 84, 38, cream, { weight: 650, space: 3 });
    text(c, d.dj, 1009, 84, 38, cream, { font: sans, weight: 600, align: "right", max: d.recent ? 280 : 495 });
    rect(c, 70, 137, 940, 2, "#efebe276");
    if (i === 0) {
      const [h, m] = hours(d);
      const hwidth = [0, 122, 266, 422][String(h).length] ?? 445;
      const total = hwidth + 112 + 273 + 130;
      const x = (W - total) / 2;
      ink(c, h, x, 186, hwidth, 187, cream, '"Times New Roman",serif', 500, -7);
      text(c, "h", x + hwidth + 20, 326, 92, accent, { font: serif, weight: "italic 400" });
      ink(c, m, x + hwidth + 112, 186, 273, 187, cream, '"Times New Roman",serif', 500, -7);
      text(c, "m", x + hwidth + 405, 336, 86, accent, { font: serif, weight: "italic 400" });
      text(c, weekly(d) ? "DJ TIME  /  WEEK" : "DJ TIME  /  DAY", 70, 458, 34, cream, { space: 3, weight: 600 });
      if (d.djCount > 0) {
        text(c, "DJ  " + d.djCount + " 回", 580, 458, 36, cream, { align: "center", max: 310, space: 2, weight: 600 });
      }
      heatKey(c, 807, 458, ["", ...nightLights.slice(0, 2), "#ff9e65", "#fff1bb"], frost, "round");
      const cols = ["#c4e5ff3b", nightLights[0], nightLights[1], "#ff9e65", "#fff1bb"];
      heat(c, d, 69, 523, 940, 493, {
        cols,
        label: frost,
        draw: (ctx, x, y, size, level, col) => {
          if (level >= 3) glow(ctx, x, y, size, col, 0.42);
          dot(ctx, x, y, size * (level ? 0.384 : 0.24), col);
          if (level === 4) sparkle(ctx, x, y, size * 0.54, "#fffbd4", size * 0.55);
        },
      });
      text(c, d.n + "   TRACKS    /    " + d.artists + "   ARTISTS", 540, 1092, 37, cream, {
        align: "center",
        space: 3,
        max: 940,
      });
    } else if (i === 1) {
      ink(c, "BPM × KEY", 71, 197, 937, 122, cream, serif, 500, -7);
      text(c, d.known + " 曲を集計", 70, 392, 31, frost, { font: jp, weight: 600 });
      text(c, "KEY  1–12    /    A・B 合算", 1010, 392, 29, frost, { font: jp, align: "right", weight: 600 });
      const style = {
        label: cream,
        colors: nightLights,
        empty: "#e4ecff55",
        guide: "#e2e9ff1f",
        point: (c, x, y, r, col, n, t, row) => {
          if (n && t >= 0.5 && row >= 0) glow(c, x, y, r * 1.7, col, 0.27);
          dot(c, x, y, r, col);
          if (n && t > 0.78) {
            glow(c, x, y, r, "#ffffe4", 0.48);
            sparkle(c, x, y, r * 0.63, "#fffff1", r * 0.66);
          }
        },
      };
      chart(c, d, 66, 451, 948, 579, style);
      keyLegend(c, d, 78, 1106, 932, style);
    } else {
      titleYear(c, d, 71, 184, 938, 896, {
        fill: "#fff3d4",
        outside: "#ffe5d3db",
        inside: "#b34f5b",
        rows: 22,
        margin: 19,
        figures: '"Times New Roman",serif',
        weight: 700,
        spacing: -13,
      });
      text(c, d.n + "   TRACKS", 72, 1140, 32, cream, { weight: 700, space: 3 });
      text(c, [d.artist, d.titles[0]].filter(Boolean).join("   /   "), 1007, 1140, 31, cream, {
        align: "right",
        max: 621,
        font: jp,
        weight: 600,
      });
    }
    text(c, ["DJ Calendar", "Tempo & Key", "Tracks Played"][i], 70, 1518, 41, cream, {
      font: mincho,
      weight: 600,
      space: 4,
    });
    text(c, "0" + (i + 1) + "   /   03", 1010, 1518, 33, frost, { font: mono, align: "right", space: 2 });
    grain(c, 0.138);
  }

  const parts = ["DJ時間のヒートマップ", "BPM × KEY", "曲名で描く年"];
  function draw(canvas, data, index) {
    canvas.width = W;
    canvas.height = H;
    dawn(canvas.getContext("2d"), data, index);
  }
  return { width: W, height: H, scenes: timesOfDay, parts, dateCells, draw };
})();
