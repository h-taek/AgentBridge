(() => {
  // packages/ui/src/board/boardLayout.ts
  var CARD_SIZE_RATIO = { small: 0.13, medium: 0.165, large: 0.2 };
  var CARD_FRAME = 40;
  function cardSide(k) {
    return CARD_FRAME + SPRITE_H * k;
  }
  function spriteScaleFor(screenHeight, size) {
    const target = screenHeight * CARD_SIZE_RATIO[size];
    return Math.max(2, Math.round((target - CARD_FRAME) / SPRITE_H));
  }
  function boardGeometry(k) {
    const side = cardSide(k);
    const gap = 2 * Math.round(side / 20);
    return { ...BOARD_GEOMETRY, cardW: side, cardH: side, colGap: gap, rowGap: gap };
  }
  var BOARD_GEOMETRY = {
    cardW: 160,
    cardH: 160,
    // 카드 사이 간격은 가로세로 같다. 묶음 박스 테두리는 간격 한가운데를 지난다.
    colGap: 16,
    rowGap: 16,
    padX: 10,
    padTop: 16,
    padBottom: 12,
    stroke: 3
  };
  var SPRITE_W = 26;
  var SPRITE_H = 30;
  var CARD_CONTENT = {
    border: 3,
    pad: 7,
    nameSize: 13,
    nameLine: 17,
    timeSize: 11
  };
  var PIXEL = 3;
  var BOX_SPACE = 2;
  var LABEL_INSET = 3 * PIXEL;
  function columns(width, cardW, gap) {
    return Math.max(1, Math.floor((width + gap) / (cardW + gap)));
  }
  function snakeCell(k, cols) {
    const r = Math.floor(k / cols);
    const c = k % cols;
    return { r, c: r % 2 === 1 ? cols - 1 - c : c };
  }
  function pixelCorner(x0, y0, sx, sy, t, notch, step) {
    const P = PIXEL;
    const place = (lx, ly, w, h) => [
      sx > 0 ? x0 + lx : x0 - lx - w,
      sy > 0 ? y0 + ly : y0 - ly - h,
      w,
      h
    ];
    notch.push(place(0, 0, 3 * P, P), place(0, P, P, 2 * P));
    step.push(
      place(3 * P, 0, t, P + t),
      place(P, P, 2 * P + t, t),
      place(P, P, t, 2 * P + t),
      place(0, 3 * P, P + t, t)
    );
  }
  function pixelInnerCorner(x0, y0, qx, qy, notch, step) {
    const u = PIXEL;
    const place = (i, j, w, h) => [
      qx > 0 ? x0 + i * u : x0 - (i + w) * u,
      qy > 0 ? y0 + j * u : y0 - (j + h) * u,
      w * u,
      h * u
    ];
    notch.push(place(-1, -1, 3, 1), place(-1, 0, 1, 2));
    step.push(place(0, 0, 2, 1), place(0, 1, 1, 1));
  }
  function boxes(cells, g) {
    const ex = g.colGap / 2 - BOX_SPACE / 2;
    const ey = g.rowGap / 2 - BOX_SPACE / 2;
    const s = g.stroke;
    const tw = g.cardW;
    const th = g.cardH;
    const outer = [];
    const inner = [];
    const notch = [];
    const step = [];
    const key = (r, c) => `${r}:${c}`;
    const map = new Map(cells.map((c) => [key(c.r, c.c), c]));
    for (const c of cells) {
      const left = map.has(key(c.r, c.c - 1));
      const right = map.has(key(c.r, c.c + 1));
      const up = map.has(key(c.r - 1, c.c));
      const down = map.has(key(c.r + 1, c.c));
      const x0 = c.x - ex;
      const x1 = c.x + tw + ex;
      const y0 = c.y - ey;
      const y1 = c.y + th + ey;
      if (!left && !up) pixelCorner(x0, y0, 1, 1, s, notch, step);
      if (!right && !up) pixelCorner(x1, y0, -1, 1, s, notch, step);
      if (!left && !down) pixelCorner(x0, y1, 1, -1, s, notch, step);
      if (!right && !down) pixelCorner(x1, y1, -1, -1, s, notch, step);
      for (const h of [-1, 1]) {
        for (const v of [-1, 1]) {
          const side = map.has(key(c.r, c.c + h));
          const vert = map.get(key(c.r + v, c.c));
          const diag = map.has(key(c.r + v, c.c + h));
          if (side || !vert || !diag) continue;
          const cx = h > 0 ? x1 : x0;
          const cy = v < 0 ? vert.y + th + ey : vert.y - ey;
          pixelInnerCorner(cx, cy, h, v > 0 ? -1 : 1, notch, step);
        }
      }
    }
    for (const c of cells) {
      outer.push([c.x - ex, c.y - ey, tw + 2 * ex, th + 2 * ey]);
      inner.push([c.x - ex + s, c.y - ey + s, tw + 2 * ex - 2 * s, th + 2 * ey - 2 * s]);
      const right = map.get(key(c.r, c.c + 1));
      if (right) {
        const x0 = c.x + tw + ex;
        const w = right.x - ex - x0;
        outer.push([x0, c.y - ey, w, th + 2 * ey]);
        inner.push([x0 - s - 1, c.y - ey + s, w + 2 * s + 2, th + 2 * ey - 2 * s]);
      }
      const down = map.get(key(c.r + 1, c.c));
      const diag = map.get(key(c.r + 1, c.c + 1));
      if (right && down && diag) {
        const x0 = c.x + tw + ex;
        const y0 = c.y + th + ey;
        const w = right.x - ex - x0;
        const h = diag.y - ey - y0;
        outer.push([x0, y0, w, h]);
        inner.push([x0 - s - 1, y0 - s - 1, w + 2 * s + 2, h + 2 * s + 2]);
      }
      if (down) {
        const y0 = c.y + th + ey;
        const h = down.y - ey - y0;
        outer.push([c.x - ex, y0, tw + 2 * ex, h]);
        inner.push([c.x - ex + s, y0 - s - 1, tw + 2 * ex - 2 * s, h + 2 * s + 2]);
      }
    }
    return { outer, inner, notch, step };
  }
  function center(g, cols, width) {
    const grid2 = cols * g.cardW + (cols - 1) * g.colGap;
    const padX = Math.floor((width - grid2) / 2);
    return padX > g.padX ? { ...g, padX } : g;
  }
  function layoutBoard(counts, width, base = BOARD_GEOMETRY) {
    const cols = columns(width - 2 * base.padX, base.cardW, base.colGap);
    const g = center(base, cols, width);
    const cells = [];
    let k = 0;
    counts.forEach((n, group) => {
      for (let index = 0; index < n; index++, k++) {
        const { r, c } = snakeCell(k, cols);
        cells.push({ group, index, r, c, x: g.padX + c * (g.cardW + g.colGap), y: g.padTop + r * (g.cardH + g.rowGap) });
      }
    });
    counts.forEach((_, group) => {
      cells.filter((c) => c.group === group).sort((a, b) => a.r - b.r || a.c - b.c).forEach((c, i) => c.index = i);
    });
    const ex = g.colGap / 2 - BOX_SPACE / 2;
    const ey = g.rowGap / 2 - BOX_SPACE / 2;
    const out = counts.map((_, group) => {
      const own = cells.filter((c) => c.group === group);
      const first = own.find((c) => c.index === 0);
      if (!first) return { ...boxes(own, g), label: { x: 0, y: 0, maxW: 0 } };
      const rowRight = Math.max(...own.filter((c) => c.r === first.r).map((c) => c.x)) + g.cardW + ex;
      const x = first.x - ex + LABEL_INSET;
      return {
        ...boxes(own, g),
        label: { x, y: first.y - ey, maxW: Math.max(0, rowRight - LABEL_INSET - x) }
      };
    });
    const rows = k === 0 ? 0 : Math.floor((k - 1) / cols) + 1;
    return {
      cols,
      width: 2 * g.padX + cols * g.cardW + (cols - 1) * g.colGap,
      height: rows === 0 ? 0 : g.padTop + rows * (g.cardH + g.rowGap) - g.rowGap + g.padBottom,
      cells,
      boxes: out
    };
  }

  // packages/ui/src/board/boardHats.ts
  var HAT_ROWS = {
    beanie: ["...p...", ".hhhhh.", "hhhhhhh"],
    cap: [".hhhh...", "hhhhhh..", "hhhhhhhh"],
    top: [".hhhh.", ".hhhh.", "hhhhhh"],
    bow: ["hh.hh", "hhhhh", ".h.h."]
  };
  var HAT_SHAPES = ["beanie", "cap", "top", "bow"];
  var HAT_COLORS = ["#4cc9f0", "#f72585", "#ffd166", "#06d6a0", "#9b5de5", "#ff8c42"];
  var HAT_POM = "#f4f4f4";
  function hatFor(sessionId) {
    let h = 0;
    for (let i = 0; i < sessionId.length; i++) h = h * 31 + sessionId.charCodeAt(i) >>> 0;
    return {
      shape: HAT_SHAPES[h % HAT_SHAPES.length],
      color: HAT_COLORS[Math.floor(h / HAT_SHAPES.length) % HAT_COLORS.length]
    };
  }

  // packages/ui/src/board/boardSprites.ts
  var W = SPRITE_W;
  var H = SPRITE_H;
  var COL = {
    clay: "#d97757",
    eye: "#1b1b22",
    cxB: "#5a7bff",
    cxD: "#3c55c9",
    cxS: "#1a2147",
    cxC: "#7ff3ff",
    bellHi: "#f4f7ff",
    bell: "#dde5fb",
    bellLo: "#c3cff2",
    hollow: "#4b5187",
    tent: "#d9e2fb",
    tentTip: "#f4f7ff",
    jEye: "#262a52",
    rim: ["#4f8bff", "#e8505b", "#f7b52b", "#3fbf6f"],
    shine: "#ffffff"
  };
  function greyOf(hex, dark = false) {
    const n = parseInt(hex.slice(1), 16);
    let l = 0.299 * (n >> 16) + 0.587 * (n >> 8 & 255) + 0.114 * (n & 255);
    if (dark) l = l * 0.55 + 10;
    const v = Math.round(l).toString(16).padStart(2, "0");
    return `#${v}${v}${v}`;
  }
  var COL_CLOSED = {
    ...COL,
    clay: greyOf(COL.clay),
    cxB: greyOf(COL.cxB),
    cxD: greyOf(COL.cxD),
    bellHi: greyOf(COL.bellHi, true),
    bell: greyOf(COL.bell, true),
    bellLo: greyOf(COL.bellLo, true),
    hollow: greyOf(COL.hollow, true),
    tent: greyOf(COL.tent, true),
    tentTip: greyOf(COL.tentTip, true),
    jEye: greyOf(COL.jEye, true),
    shine: greyOf(COL.shine, true)
  };
  function px(ctx, x, y, w, h, c) {
    ctx.fillStyle = c;
    ctx.fillRect(Math.round(x), Math.round(y), w, h);
  }
  function grid(ctx, rows, pal, ox, oy, ys = 1) {
    for (let y = 0; y < rows.length; y++) {
      const r = rows[y];
      for (let x = 0; x < r.length; x++) {
        const c = pal[r[x]];
        if (c) px(ctx, ox + x, oy + y * ys, 1, ys, c);
      }
    }
  }
  function hat(ctx, h, cx, topY) {
    if (!h) return;
    const rows = HAT_ROWS[h.shape];
    grid(ctx, rows, { h: h.color, p: HAT_POM }, Math.round(cx - rows[0].length / 2), topY - rows.length);
  }
  var GLYPH = {
    "!": ["#", "#", "#", ".", "#"],
    "?": ["###", "..#", ".##", "...", ".#."],
    z: ["###", "..#", ".#.", "#..", "###"],
    ok: ["....#", "...#.", "#.#..", ".#..."],
    x: ["#...#", ".#.#.", "..#..", ".#.#.", "#...#"]
  };
  function glyph(ctx, g, ox, oy, c) {
    const rows = GLYPH[g];
    for (let y = 0; y < rows.length; y++)
      for (let x = 0; x < rows[y].length; x++) if (rows[y][x] === "#") px(ctx, ox + x, oy + y, 1, 1, c);
  }
  function bubble(ctx, state, f, p) {
    if (state === "waiting" && f % 8 < 6) glyph(ctx, "!", W - 4, 2, p.wait);
    if (state === "quiet") glyph(ctx, "?", W - 5, 2, p.quiet);
    if (state === "done") glyph(ctx, "ok", W - 6, 3, p.done);
    if (state === "failed") glyph(ctx, "x", W - 6, 2, p.fail);
    if (state === "idle") {
      const t = f % 16;
      glyph(ctx, "z", W - 5, 8 - Math.floor(t / 4), p.idle);
      if (t >= 8) {
        ctx.globalAlpha = 0.55;
        glyph(ctx, "z", W - 9, 12 - Math.floor((t - 8) / 4), p.idle);
        ctx.globalAlpha = 1;
      }
    }
  }
  var CL = {
    top: "...############...",
    topArms: ".#.############.#.",
    eyes: {
      open: "...##e######e##...",
      left: "...#e######e###...",
      right: "...###e######e#...",
      closed: "...############..."
    },
    mid: ".################.",
    midNoArms: "...############...",
    low: "...############...",
    feet: {
      both: "....#.#....#.#....",
      left: "....#.#...........",
      right: "...........#.#...."
    }
  };
  function drawClaude(ctx, state, f, p, col, hh) {
    const ox = 4;
    let oy = H - 3 - 10;
    let eyes = "open";
    let arms = "down";
    let feet = "both";
    if (state === "running") {
      feet = f % 4 < 2 ? "left" : "right";
      if (f % 2) oy -= 1;
    }
    if (state === "waiting") {
      arms = "up";
      if (f % 6 < 3) oy -= 1;
    }
    if (state === "done") eyes = f % 24 < 12 ? "left" : "right";
    if (state === "quiet") eyes = f % 32 < 16 ? "open" : "left";
    if (state === "idle") eyes = "closed";
    let eyeRow = CL.eyes[eyes];
    if (arms === "up") eyeRow = ".#." + eyeRow.slice(3, 15) + ".#.";
    const rows = [
      arms === "up" ? CL.topArms : CL.top,
      eyeRow,
      arms === "up" ? CL.midNoArms : CL.mid,
      CL.low,
      CL.feet[feet]
    ];
    grid(ctx, rows, { "#": col.clay, e: col.eye }, ox, oy, 2);
    if (eyes === "closed") {
      px(ctx, ox + 4, oy + 3, 2, 1, col.eye);
      px(ctx, ox + 12, oy + 3, 2, 1, col.eye);
    }
    hat(ctx, hh, ox + 9, oy);
    bubble(ctx, state, f, p);
  }
  var CX_BASE = [
    "....BBB..BBB....",
    "..BBBBBBBBBBBB..",
    ".BBBBBBBBBBBBBB.",
    ".BBSSSSSSSSSSBB.",
    "BBSSSSSSSSSSSSBB",
    "BBSSSSSSSSSSSSBB",
    "BBSSSSSSSSSSSSBB",
    "BBSSSSSSSSSSSSBB",
    ".BSSSSSSSSSSSSB.",
    ".BBSSSSSSSSSSBB.",
    "..BBBBBBBBBBBB..",
    "....DBBBBBBD....",
    "...DBBcBcBBBD...",
    "..DDBBBBBBBBDD..",
    "....BBBBBBBB....",
    "....BB....BB...."
  ];
  var CX_FACE = {
    prompt: [[4, 5], [5, 6], [4, 7]],
    cursor: [[8, 7], [9, 7], [10, 7], [11, 7]],
    sleep: [[4, 6], [6, 6], [5, 7], [9, 6], [11, 6], [10, 7]],
    happy: [[5, 5], [4, 6], [6, 6], [10, 5], [9, 6], [11, 6]],
    tall: [[5, 5], [5, 6], [5, 7], [10, 5], [10, 6], [10, 7]],
    dots: [[5, 6], [10, 6]]
  };
  function drawCodex(ctx, state, f, p, col, hh) {
    const ox = 5;
    let oy = H - 3 - 16;
    const rows = CX_BASE.map((r) => r.split(""));
    const put = (list) => {
      list.forEach(([x, y]) => {
        rows[y][x] = "c";
      });
    };
    if (state === "running") {
      put(CX_FACE.prompt);
      if (f % 6 < 3) put(CX_FACE.cursor);
      if (f % 4 >= 2) oy -= 1;
    }
    if (state === "waiting") {
      put(CX_FACE.tall);
      if (f % 6 < 3) oy -= 1;
    }
    if (state === "done") put(CX_FACE.happy);
    if (state === "quiet") put(CX_FACE.dots);
    if (state === "idle") put(CX_FACE.sleep);
    grid(ctx, rows.map((r) => r.join("")), { B: col.cxB, D: col.cxD, S: col.cxS, c: col.cxC }, ox, oy);
    hat(ctx, hh, ox + 8, oy);
    bubble(ctx, state, f, p);
  }
  var JELLY = {
    bellH: 6,
    half: (y) => Math.max(2, Math.round(6 * Math.sqrt(Math.max(0, 1 - Math.pow((5 - y) / 6, 2))))),
    tentacles: [
      { x: -5, len: 13, w: 2 },
      { x: -1, len: 4, w: 1 },
      { x: 1, len: 5, w: 1 },
      { x: 4, len: 13, w: 2 }
    ],
    spread: 0.7
  };
  var AMP = { running: 1.5, done: 0.8, quiet: 0.4, idle: 0 };
  function drawJelly(ctx, state, f, p, col, hh) {
    const v = JELLY;
    const cx = 13;
    const sleeping = state === "idle";
    const bobCycle = [0, 0, -1, -1, -2, -2, -1, -1];
    let top = 3;
    if (state === "running" || state === "quiet") top += bobCycle[f % 8];
    if (state === "done") top += bobCycle[Math.floor(f / 2) % 8];
    const restLen = H - 1 - (top + v.bellH + 1);
    if (sleeping) top = H - 2 - v.bellH - 4;
    const pulse = state === "running" && f % 6 >= 3 ? -1 : 0;
    const amp = AMP[state] ?? 0.5;
    const rimY = top + v.bellH;
    v.tentacles.forEach((t, i) => {
      const len = sleeping ? Math.min(4, t.len) : Math.min(t.len, restLen);
      const spread = sleeping ? 1.6 : v.spread;
      for (let s = 1; s <= len; s++) {
        const k = s / Math.max(1, t.len);
        const sway = Math.round(Math.sin(f * 0.6 + i * 1.3 + s * 0.55) * amp * k);
        let x = cx + t.x + Math.round(t.x * spread * k) + sway;
        let y = rimY + s;
        if (sleeping) {
          y = Math.min(y, H - 2);
          if (s > 2) x += Math.sign(t.x || 1) * (s - 2);
        }
        px(ctx, x, y, t.w, 1, s === len ? col.tentTip : col.tent);
      }
    });
    const hb = v.half(v.bellH - 1) + pulse;
    px(ctx, cx - hb + 2, rimY + 1, hb * 2 - 3, 1, col.hollow);
    px(ctx, cx - hb + 4, rimY + 2, Math.max(1, hb * 2 - 7), 1, col.hollow);
    for (let y = 0; y < v.bellH; y++) {
      const hh2 = v.half(y) + (y >= v.bellH / 2 ? pulse : 0);
      const c = y < 2 ? col.bellHi : y < v.bellH - 2 ? col.bell : col.bellLo;
      px(ctx, cx - hh2, top + y, hh2 * 2 + 1, 1, c);
    }
    px(ctx, cx - Math.max(0, v.half(2) - 1), top + 2, 1, 1, col.shine);
    const rh = v.half(v.bellH - 1) + pulse + 1;
    for (let x = -rh; x <= rh; x++) {
      const idx = Math.min(3, Math.floor((x + rh) / (2 * rh + 1) * 4));
      px(ctx, cx + x, rimY, 1, 1, col.rim[idx]);
    }
    const ey = rimY - 2;
    if (sleeping) {
      px(ctx, cx - 4, ey, 2, 1, col.jEye);
      px(ctx, cx + 3, ey, 2, 1, col.jEye);
    } else if (state === "done") {
      for (const x of [cx - 3, cx + 3]) {
        px(ctx, x, ey - 1, 1, 1, col.jEye);
        px(ctx, x - 1, ey, 1, 1, col.jEye);
        px(ctx, x + 1, ey, 1, 1, col.jEye);
      }
    } else {
      px(ctx, cx - 3, ey - 1, 1, 2, col.jEye);
      px(ctx, cx + 3, ey - 1, 1, 2, col.jEye);
    }
    hat(ctx, hh, cx + 1, top);
    bubble(ctx, state, f, p);
  }
  var EYE = { frame: "#f4f2f2", edge: "#c9c4c4", inside: "#1a1717", eye: "#a9a4a4", glint: "#ffffff" };
  var EYE_CLOSED = { ...EYE, frame: "#8b8989", edge: "#757373", eye: "#6a6868", glint: "#a5a3a3" };
  var EYE_LIGHT = { frame: "#17181c", edge: "#3a3b40", inside: "#fdfcfc", eye: "#77747a", glint: "#ffffff" };
  var EYE_LIGHT_CLOSED = { ...EYE_LIGHT, frame: "#9b9a9c", edge: "#b0afb1", eye: "#b0afb1" };
  var EYE_SWEEP = [0, 1, 2, 3, 4, 4, 3, 2, 1, 0];
  function drawEye(ctx, state, f, p, c, hh) {
    const run = state === "running";
    const ox = 6;
    const oy = H - 4 - 14 - (run && f % 4 >= 2 ? 1 : 0);
    [ox + 2, ox + 10].forEach((x, i) => {
      const lifted = run && f % 4 < 2 === (i === 0);
      px(ctx, x, H - 4, 2, lifted ? 1 : 2, c.edge);
      px(ctx, x - 1, H - 2, 4, 1, c.edge);
    });
    px(ctx, ox, oy, 14, 14, c.frame);
    px(ctx, ox, oy + 13, 14, 1, c.edge);
    px(ctx, ox + 3, oy + 3, 8, 8, c.inside);
    if (state === "idle") px(ctx, ox + 4, oy + 8, 6, 1, c.eye);
    else {
      const x = ox + 3 + (run ? EYE_SWEEP[f % 10] : state === "quiet" ? f % 32 < 16 ? 1 : 3 : 2);
      px(ctx, x, oy + 5, 4, 5, c.eye);
      px(ctx, x + 1, oy + 6, 2, 2, c.glint);
    }
    hat(ctx, hh, ox + 7, oy);
    bubble(ctx, state, f, p);
  }
  var BIRD = { gold: "#ffcf33", low: "#c8961e", high: "#fff0a8", wing: "#ffffff", wingLow: "#cfd6e6", eye: "#2a2118" };
  var BIRD_LIGHT = { ...BIRD, gold: "#f0b41c", low: "#b98710", wing: "#dfe5f2", wingLow: "#a9b4cc" };
  var BIRD_CLOSED = { gold: "#9a9a9a", low: "#707070", high: "#b4b4b4", wing: "#a8a8a8", wingLow: "#828282", eye: "#2a2a2a" };
  var BIRD_BODY = [
    "...gggggg...",
    ".gghhgggggg.",
    ".ghhggggggg.",
    "gggggggggggg",
    "gggggggggggg",
    "gggggggggggg",
    "gggggggggggg",
    "gggggggggggd",
    ".gggggggggd.",
    ".ddggggggdd.",
    "...dddddd..."
  ];
  var WING_UP = ["WW....", "WWWW..", "VWWWWW", ".VWWWW", "..VWWW", "....VW"];
  var WING_MID = ["......", "WWWWWW", "VWWWWW", ".VVWWW", "...VVW"];
  var WING_DOWN = ["......", "...WWW", "..WWWW", ".WWWWV", ".WWWV.", ".WWV..", ".WV..."];
  var BIRD_BOB = [0, 0, -1, -1, -2, -2, -1, -1];
  function drawBird(ctx, state, f, p, c, hh) {
    const resting = state === "idle";
    const run = state === "running";
    const ox = 7;
    const lift = run ? BIRD_BOB[f % 8] : state === "failed" ? 2 : BIRD_BOB[Math.floor(f / 2) % 8];
    const oy = resting ? H - 13 : H - 19 + lift;
    const wing = resting || state === "failed" ? WING_DOWN : run ? [WING_UP, WING_MID, WING_DOWN, WING_MID][f % 4] : [WING_UP, WING_MID, WING_MID, WING_UP][Math.floor(f / 4) % 4];
    const wy = oy + (wing === WING_UP ? 0 : 2);
    const feathers = { W: c.wing, V: c.wingLow };
    grid(ctx, wing, feathers, ox - 5, wy);
    grid(ctx, wing.map((r) => [...r].reverse().join("")), feathers, ox + 11, wy);
    grid(ctx, BIRD_BODY, { g: c.gold, d: c.low, h: c.high }, ox, oy);
    if (resting) {
      px(ctx, ox + 2, oy + 6, 2, 1, c.eye);
      px(ctx, ox + 8, oy + 6, 2, 1, c.eye);
    } else {
      const look = state === "done" ? f % 24 < 12 ? -1 : 1 : state === "quiet" ? f % 32 < 16 ? 0 : -1 : 0;
      px(ctx, ox + 3 + look, oy + 5, 1, 2, c.eye);
      px(ctx, ox + 8 + look, oy + 5, 1, 2, c.eye);
      px(ctx, ox + 3, oy + 11, 2, 2, c.low);
      px(ctx, ox + 7, oy + 11, 2, 2, c.low);
    }
    hat(ctx, hh, ox + 6, oy);
    bubble(ctx, state, f, p);
  }
  function drawSprite(ctx, harness, state, frame, p, hh, light = false) {
    ctx.clearRect(0, 0, W, H);
    const closed = state === "closed";
    const st = closed ? "idle" : state;
    const f = closed ? 0 : frame;
    const pal = closed ? { ...p, idle: "transparent" } : p;
    const col = closed ? COL_CLOSED : COL;
    if (harness === "claude") drawClaude(ctx, st, f, pal, col, hh);
    else if (harness === "codex") drawCodex(ctx, st, f, pal, col, hh);
    else if (harness === "opencode") drawEye(ctx, st, f, pal, light ? closed ? EYE_LIGHT_CLOSED : EYE_LIGHT : closed ? EYE_CLOSED : EYE, hh);
    else if (harness === "hermes") drawBird(ctx, st, f, pal, closed ? BIRD_CLOSED : light ? BIRD_LIGHT : BIRD, hh);
    else drawJelly(ctx, st === "waiting" ? "running" : st, f, pal, col, hh);
  }

  // packages/ui/src/board/board.ts
  var SVG_NS = "http://www.w3.org/2000/svg";
  var FRAME_MS = 125;
  var BOX_COLORS = 5;
  var boxColor = (i) => `var(--board-ws-${i % BOX_COLORS})`;
  var HIDDEN_COLOR = "var(--board-hidden)";
  var AUTO_SCROLL_EDGE = 40;
  var AUTO_SCROLL_MAX = 16;
  var EYE2 = ["x...........x", ".x.........x.", "..xxxxxxxxx..", ".x..x...x..x.", "x...x...x...x"];
  var EYE_SCALE = 4;
  var keyOf = (workspaceId, sessionId) => `${workspaceId}/${sessionId}`;
  function spriteState(c) {
    if (c.closed) return "closed";
    return c.activity === "unknown" ? "quiet" : c.activity;
  }
  var maskSeq = 0;
  function hostMark(host) {
    const mark = document.createElement("span");
    mark.className = "host";
    mark.title = host;
    mark.innerHTML = '<svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true"><rect x="3" y="4" width="18" height="12.5" rx="2"/><path d="M8.5 20.5h7M12 16.5v4"/></svg>';
    return mark;
  }
  function rect(a, cls, color) {
    const r = document.createElementNS(SVG_NS, "rect");
    r.setAttribute("x", String(a[0]));
    r.setAttribute("y", String(a[1]));
    r.setAttribute("width", String(a[2]));
    r.setAttribute("height", String(a[3]));
    r.setAttribute("class", cls);
    r.style.setProperty("--ws", color);
    return r;
  }
  function gridBase(layout) {
    const g = boardGeometry(layout.scale);
    return {
      g,
      width: 2 * g.padX + layout.cols * g.cardW + (layout.cols - 1) * g.colGap,
      height: g.padTop + layout.rows * (g.cardH + g.rowGap) - g.rowGap + g.padBottom
    };
  }
  function mountBoard(el, opts) {
    const { post, layout: layoutOpt } = opts;
    const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)");
    el.classList.add("board-view");
    el.dataset.layout = layoutOpt.kind;
    const sizer = document.createElement("div");
    sizer.className = "board-sizer";
    const root = document.createElement("div");
    root.className = "board-canvas";
    sizer.append(root);
    el.append(sizer);
    let disposed = false;
    let windows = [];
    let cardSize = "medium";
    let hideHint = "";
    let laidWidth = 0;
    let laidHeight = 0;
    let laidScreen = 0;
    let frame = 0;
    let timer;
    let colors;
    const sprites = [];
    let expanded = false;
    let busy = false;
    let pending = false;
    let suppressClick = false;
    let cancelDrag;
    const selected = /* @__PURE__ */ new Set();
    function palette() {
      const cs = getComputedStyle(el);
      const v = (name) => cs.getPropertyValue(name).trim();
      return { run: v("--board-run"), wait: v("--board-wait"), done: v("--board-done"), quiet: v("--board-quiet"), idle: v("--board-idle"), fail: v("--board-fail") };
    }
    function drawAll() {
      colors ??= palette();
      const body = document.body.classList;
      const light = body.contains("vscode-light") || body.contains("vscode-high-contrast-light");
      for (const s of sprites) drawSprite(s.ctx, s.harness, s.state, frame, colors, s.hat, light);
    }
    function finishBusy() {
      busy = false;
      if (pending) {
        pending = false;
        render();
      }
    }
    function editInPlace(target, current, save) {
      target.addEventListener("click", (e) => {
        e.stopPropagation();
        if (suppressClick || target.querySelector("input")) return;
        busy = true;
        const input = document.createElement("input");
        input.className = "rename";
        input.value = current();
        input.spellcheck = false;
        target.replaceChildren(input);
        input.focus();
        input.select();
        let done = false;
        const finish = (keep) => {
          if (done) return;
          done = true;
          const v = input.value.trim();
          if (keep && v && v !== current()) save(v);
          pending = true;
          finishBusy();
        };
        input.addEventListener("keydown", (ev) => {
          ev.stopPropagation();
          if (ev.key === "Enter") finish(true);
          else if (ev.key === "Escape") finish(false);
        });
        input.addEventListener("blur", () => finish(true));
        input.addEventListener("click", (ev) => ev.stopPropagation());
        input.addEventListener("pointerdown", (ev) => ev.stopPropagation());
      });
    }
    function currentCard(workspaceId, sessionId) {
      return windows.find((w) => w.workspaceId === workspaceId)?.cards.find((c) => c.sessionId === sessionId);
    }
    function clearSelection() {
      if (selected.size === 0) return;
      selected.clear();
      for (const c of root.querySelectorAll(".card.selected")) c.classList.remove("selected");
    }
    function setHidden(cards, hidden) {
      if (cards.length === 0) return;
      for (const { workspaceId, sessionId } of cards) {
        const c = currentCard(workspaceId, sessionId);
        if (c) c.hidden = hidden;
      }
      post({ type: "hide", cards: cards.map(({ workspaceId, sessionId }) => ({ workspaceId, sessionId })), hidden });
    }
    let zoom = 1;
    function draggable(card2, workspaceId, c) {
      card2.addEventListener("pointerdown", (e) => {
        if (e.button !== 0 || busy || e.shiftKey) return;
        const sx = e.clientX;
        const sy = e.clientY;
        let px2 = sx;
        let py = sy;
        let ghost;
        let scroller;
        let dx = 0;
        let dy = 0;
        let ox = 0;
        let oy = 0;
        const own = keyOf(workspaceId, c.sessionId);
        const group = () => {
          const keys = selected.has(own) ? [...selected] : [own];
          return keys.flatMap((k) => {
            const [w, sid] = k.split("/");
            const now = currentCard(w, sid);
            return now ? [{ workspaceId: w, sessionId: sid, hidden: now.hidden }] : [];
          });
        };
        const hitAt = (x, y) => {
          if (ghost) ghost.style.display = "none";
          const hit = document.elementFromPoint(x, y);
          if (ghost) ghost.style.display = "";
          return hit;
        };
        const markOver = () => {
          root.querySelector(".zone")?.classList.toggle("over", !!hitAt(px2, py)?.closest(".zone"));
        };
        const autoScroll = () => {
          const box = el.getBoundingClientRect();
          const top = Math.max(0, box.top);
          const bottom = Math.min(window.innerHeight, box.bottom);
          const step = py > bottom - AUTO_SCROLL_EDGE ? Math.ceil((py - (bottom - AUTO_SCROLL_EDGE)) / AUTO_SCROLL_EDGE * AUTO_SCROLL_MAX) : py < top + AUTO_SCROLL_EDGE ? -Math.ceil((top + AUTO_SCROLL_EDGE - py) / AUTO_SCROLL_EDGE * AUTO_SCROLL_MAX) : 0;
          if (step !== 0) {
            el.scrollBy(0, step);
            markOver();
          }
          scroller = window.requestAnimationFrame(autoScroll);
        };
        const place = () => {
          if (!ghost) return;
          ghost.style.left = `${px2 - dx - ox}px`;
          ghost.style.top = `${py - dy - oy}px`;
        };
        const move = (ev) => {
          px2 = ev.clientX;
          py = ev.clientY;
          if (!ghost) {
            if (Math.hypot(px2 - sx, py - sy) < 4) return;
            busy = true;
            const r = card2.getBoundingClientRect();
            dx = sx - r.left;
            dy = sy - r.top;
            ghost = card2.cloneNode(true);
            ghost.classList.add("ghost");
            ghost.classList.remove("selected");
            const from = card2.querySelector("canvas");
            const to = ghost.querySelector("canvas");
            if (from && to) to.getContext("2d")?.drawImage(from, 0, 0);
            if (zoom !== 1) {
              ghost.style.transformOrigin = "0 0";
              ghost.style.transform = `scale(${zoom})`;
            }
            const n = group().length;
            if (n > 1) {
              const badge = document.createElement("span");
              badge.className = "count";
              badge.textContent = String(n);
              ghost.appendChild(badge);
            }
            el.appendChild(ghost);
            ghost.style.left = "0px";
            ghost.style.top = "0px";
            const at = ghost.getBoundingClientRect();
            ox = at.left;
            oy = at.top;
            for (const k of selected.has(own) ? selected : [own]) {
              root.querySelector(`[data-key="${CSS.escape(k)}"]`)?.classList.add("lifted");
            }
            el.classList.add("dragging");
            scroller = window.requestAnimationFrame(autoScroll);
          }
          place();
          markOver();
        };
        const stop = () => {
          window.removeEventListener("pointermove", move);
          window.removeEventListener("pointerup", up);
          window.removeEventListener("pointercancel", up);
          if (scroller !== void 0) window.cancelAnimationFrame(scroller);
          scroller = void 0;
          ghost?.remove();
          el.classList.remove("dragging");
          cancelDrag = void 0;
        };
        const up = (ev) => {
          const dragged = ghost !== void 0;
          const hit = dragged ? hitAt(ev.clientX, ev.clientY) : null;
          stop();
          if (!dragged) return;
          suppressClick = true;
          window.setTimeout(() => {
            suppressClick = false;
          }, 0);
          const cards = group();
          if (hit?.closest(".zone")) {
            setHidden(cards.filter((x) => !x.hidden), true);
            clearSelection();
          } else if (c.hidden && !hit?.closest(".card.hidden")) {
            setHidden(cards.filter((x) => x.hidden), false);
            clearSelection();
          }
          pending = true;
          finishBusy();
        };
        cancelDrag = stop;
        window.addEventListener("pointermove", move);
        window.addEventListener("pointerup", up);
        window.addEventListener("pointercancel", up);
      });
    }
    function card(c, workspaceId, color, x, y, g, scale) {
      const b = document.createElement("div");
      b.tabIndex = 0;
      b.setAttribute("role", "button");
      b.dataset.probe = "home.card";
      const key = keyOf(workspaceId, c.sessionId);
      b.className = ["card", c.closed ? "closed" : "", c.hidden ? "hidden" : "", selected.has(key) ? "selected" : ""].filter(Boolean).join(" ");
      b.dataset.key = key;
      b.style.setProperty("--ws", color);
      b.title = c.name;
      b.style.left = `${x}px`;
      b.style.top = `${y}px`;
      b.style.width = `${g.cardW}px`;
      b.style.height = `${g.cardH}px`;
      const k = CARD_CONTENT;
      b.style.padding = `${k.border + k.pad}px`;
      const open = () => post({ type: "open", workspaceId, sessionId: c.sessionId });
      b.addEventListener("click", (e) => {
        if (suppressClick) return;
        if (e.shiftKey) {
          if (selected.has(key)) selected.delete(key);
          else selected.add(key);
          b.classList.toggle("selected", selected.has(key));
          return;
        }
        clearSelection();
        open();
      });
      b.addEventListener("keydown", (e) => {
        if (e.target !== b || e.key !== "Enter" && e.key !== " ") return;
        e.preventDefault();
        open();
      });
      draggable(b, workspaceId, c);
      const canvas = document.createElement("canvas");
      canvas.width = SPRITE_W;
      canvas.height = SPRITE_H;
      canvas.style.width = `${SPRITE_W * scale}px`;
      canvas.style.height = `${SPRITE_H * scale}px`;
      canvas.setAttribute("aria-hidden", "true");
      const ctx = canvas.getContext("2d");
      if (ctx) sprites.push({ ctx, harness: c.model, state: spriteState(c), hat: hatFor(c.sessionId) });
      const name = document.createElement("span");
      name.className = "name";
      name.textContent = c.name;
      name.style.fontSize = `${k.nameSize}px`;
      name.style.lineHeight = `${k.nameLine}px`;
      editInPlace(
        name,
        () => c.name,
        (v) => {
          const now = currentCard(workspaceId, c.sessionId);
          if (now) now.name = v;
          post({ type: "renameSession", workspaceId, sessionId: c.sessionId, name: v });
        }
      );
      const time = document.createElement("span");
      time.className = "time";
      time.textContent = c.timeAgo;
      time.style.fontSize = `${k.timeSize}px`;
      time.style.left = `${k.border + k.pad + 1}px`;
      time.style.top = `${k.border + k.pad + 1}px`;
      if (c.host) time.append(hostMark(c.host));
      b.append(canvas, name, time);
      return b;
    }
    function zone(x, y, g, count) {
      const z = document.createElement("div");
      z.className = ["zone", count === 0 ? "empty" : "", expanded ? "open" : ""].filter(Boolean).join(" ");
      z.style.left = `${x}px`;
      z.style.top = `${y}px`;
      z.style.width = `${g.cardW}px`;
      z.style.height = `${g.cardH}px`;
      z.title = hideHint;
      const cv = document.createElement("canvas");
      cv.width = EYE2[0].length;
      cv.height = EYE2.length;
      cv.style.width = `${EYE2[0].length * EYE_SCALE}px`;
      cv.style.height = `${EYE2.length * EYE_SCALE}px`;
      cv.setAttribute("aria-hidden", "true");
      const ctx = cv.getContext("2d");
      if (ctx) {
        ctx.fillStyle = (colors ??= palette()).idle;
        EYE2.forEach((row, yy) => [...row].forEach((ch, xx) => ch === "x" && ctx.fillRect(xx, yy, 1, 1)));
      }
      const num = document.createElement("span");
      num.className = "count";
      num.textContent = count > 0 ? String(count) : "";
      z.append(cv, num);
      z.addEventListener("click", () => {
        if (count === 0 || suppressClick) return;
        expanded = !expanded;
        render();
      });
      return z;
    }
    function render() {
      if (disposed) return;
      if (busy) {
        pending = true;
        return;
      }
      const viewW = el.clientWidth;
      const viewH = el.clientHeight;
      if (layoutOpt.kind === "grid" && (viewW === 0 || viewH === 0)) return;
      const focusedKey = document.activeElement?.dataset?.key;
      laidWidth = viewW;
      laidHeight = viewH;
      laidScreen = window.screen.height;
      let scale;
      let g;
      let boardW;
      if (layoutOpt.kind === "grid") {
        const base = gridBase(layoutOpt);
        scale = layoutOpt.scale;
        g = base.g;
        boardW = base.width;
        const fit = layoutOpt.fit;
        const byWidth = fit ? fit.width(viewW) / gridBase({ ...layoutOpt, cols: fit.cols }).width : viewW / base.width;
        zoom = Math.min(byWidth, viewW / base.width, viewH / base.height);
      } else {
        scale = spriteScaleFor(laidScreen, cardSize);
        g = boardGeometry(scale);
        boardW = viewW;
        zoom = 1;
      }
      const shown = windows.map((w) => ({ ...w, cards: w.cards.filter((c) => !c.hidden) })).filter((w) => w.cards.length > 0);
      const hidden = windows.flatMap((w) => w.cards.filter((c) => c.hidden).map((c) => ({ c, workspaceId: w.workspaceId })));
      const present = new Set(windows.flatMap((w) => w.cards.map((c) => keyOf(w.workspaceId, c.sessionId))));
      for (const k of selected) if (!present.has(k)) selected.delete(k);
      if (hidden.length === 0) expanded = false;
      const zoneGroup = shown.length;
      const hiddenGroup = expanded ? zoneGroup + 1 : -1;
      const counts = [...shown.map((w) => w.cards.length), 1, ...expanded ? [hidden.length] : []];
      const layout = layoutBoard(counts, boardW, g);
      sprites.length = 0;
      root.replaceChildren();
      root.style.width = `${layout.width}px`;
      root.style.height = `${layout.height}px`;
      sizer.style.width = `${layout.width * zoom}px`;
      sizer.style.height = `${layout.height * zoom}px`;
      sizer.style.marginLeft = zoom === 1 ? "" : `${Math.max(0, (viewW - layout.width * zoom) / 2)}px`;
      root.style.transform = zoom === 1 ? "" : `scale(${zoom})`;
      const svg = document.createElementNS(SVG_NS, "svg");
      svg.setAttribute("width", String(layout.width));
      svg.setAttribute("height", String(layout.height));
      svg.setAttribute("shape-rendering", "crispEdges");
      svg.setAttribute("aria-hidden", "true");
      const boxes2 = layout.boxes.map((box, i) => ({ box, color: i === hiddenGroup ? HIDDEN_COLOR : boxColor(i), i })).filter(({ i }) => i !== zoneGroup);
      const defs = document.createElementNS(SVG_NS, "defs");
      svg.appendChild(defs);
      boxes2.forEach(({ box, color }) => {
        const mask = document.createElementNS(SVG_NS, "mask");
        const id = `board-box-${++maskSeq}`;
        mask.setAttribute("id", id);
        mask.setAttribute("maskUnits", "userSpaceOnUse");
        const cut = (rects, fill) => rects.forEach((a) => {
          const r = rect(a, "", color);
          r.setAttribute("fill", fill);
          mask.appendChild(r);
        });
        cut(box.outer, "white");
        cut(box.inner, "black");
        cut(box.notch, "black");
        cut(box.step, "white");
        defs.appendChild(mask);
        const g2 = document.createElementNS(SVG_NS, "g");
        g2.setAttribute("mask", `url(#${id})`);
        [...box.outer, ...box.step].forEach((a) => g2.appendChild(rect(a, "edge", color)));
        svg.appendChild(g2);
      });
      root.appendChild(svg);
      shown.forEach((w, i) => {
        const box = layout.boxes[i];
        const label = document.createElement("div");
        label.className = "ws";
        label.style.setProperty("--ws", boxColor(i));
        label.style.left = `${box.label.x}px`;
        label.style.top = `${box.label.y}px`;
        label.style.maxWidth = `${box.label.maxW}px`;
        const text = document.createElement("span");
        text.textContent = w.title;
        editInPlace(
          text,
          () => windows.find((x) => x.workspaceId === w.workspaceId)?.title ?? w.title,
          (v) => {
            const now = windows.find((x) => x.workspaceId === w.workspaceId);
            if (now) now.title = v;
            post({ type: "renameWorkspace", workspaceId: w.workspaceId, name: v });
          }
        );
        label.append(text);
        root.appendChild(label);
      });
      for (const cell of layout.cells) {
        if (cell.group === zoneGroup) {
          root.appendChild(zone(cell.x, cell.y, g, hidden.length));
          continue;
        }
        if (cell.group === hiddenGroup) {
          const h = hidden[cell.index];
          root.appendChild(card(h.c, h.workspaceId, HIDDEN_COLOR, cell.x, cell.y, g, scale));
          continue;
        }
        const w = shown[cell.group];
        root.appendChild(card(w.cards[cell.index], w.workspaceId, boxColor(cell.group), cell.x, cell.y, g, scale));
      }
      if (focusedKey) {
        root.querySelector(`[data-key="${CSS.escape(focusedKey)}"]`)?.focus();
      }
      drawAll();
    }
    function startLoop() {
      if (timer !== void 0) window.clearInterval(timer);
      timer = void 0;
      if (document.hidden) return;
      frame = 0;
      drawAll();
      if (reduceMotion.matches) return;
      timer = window.setInterval(() => {
        frame++;
        drawAll();
      }, FRAME_MS);
    }
    const resizeObserver = new ResizeObserver(() => {
      if (el.clientWidth !== laidWidth || layoutOpt.kind === "grid" && el.clientHeight !== laidHeight) render();
    });
    resizeObserver.observe(el);
    const screenTimer = layoutOpt.kind === "sidebar" ? window.setInterval(() => {
      if (!document.hidden && window.screen.height !== laidScreen) render();
    }, 1e3) : void 0;
    const onKeydown = (e) => {
      if (e.key === "Escape" && !busy) clearSelection();
    };
    const onClick = (e) => {
      if (!e.target.closest(".card, .zone, .ws")) clearSelection();
    };
    window.addEventListener("keydown", onKeydown);
    document.addEventListener("click", onClick);
    reduceMotion.addEventListener("change", startLoop);
    document.addEventListener("visibilitychange", startLoop);
    const themeObserver = new MutationObserver(() => {
      colors = void 0;
      if (!document.hidden) render();
    });
    themeObserver.observe(document.body, { attributes: true, attributeFilter: ["class", "style"] });
    themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ["class", "style"] });
    startLoop();
    post({ type: "ready" });
    return {
      update(data) {
        windows = data.windows;
        cardSize = data.cardSize;
        hideHint = data.hideHint;
        render();
      },
      dispose() {
        if (disposed) return;
        disposed = true;
        cancelDrag?.();
        if (timer !== void 0) window.clearInterval(timer);
        if (screenTimer !== void 0) window.clearInterval(screenTimer);
        resizeObserver.disconnect();
        themeObserver.disconnect();
        window.removeEventListener("keydown", onKeydown);
        document.removeEventListener("click", onClick);
        reduceMotion.removeEventListener("change", startLoop);
        document.removeEventListener("visibilitychange", startLoop);
        sprites.length = 0;
        sizer.remove();
        el.classList.remove("board-view", "dragging");
        delete el.dataset.layout;
      }
    };
  }

  // <stdin>
  Object.assign(window, { mountBoard, drawSprite, hatFor });
})();
