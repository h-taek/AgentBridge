// README의 그림을 소개 페이지 시연에서 만든다: node apps/site/scripts/record-readme.mjs [이름 ...] (저장소 루트에서)
// 기능 표의 그림은 시연을 장면마다 녹화한 GIF, 메인 그림(hero)은 시연 재료로 짠 한 장면을 두 배 크기로 찍은 PNG다.
// 화면 없는 Chrome에서 페이지의 시계를 직접 넘기며 한 장씩 찍어 ffmpeg로 GIF를 만든다. Chrome과 ffmpeg가 필요하다.
// 창 뒤에는 macOS 배경 화면을 깐다. 배경 파일과 sips 때문에 macOS에서만 돈다.
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';

const CHROME = process.env.CHROME ?? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const SITE = 'apps/site/public', OUT = 'packages/assets/readme';
// packages/assets/readme/feature-<이름>.gif(영어), .ko.gif(한국어)가 된다. 값은 첫 화면 시연(scenes.js HERO)의 장면 번호다.
// 'subagents'는 오케스트레이션 칸의 그림이라 오케스트레이션 절의 장면(weave.js ORCH)을 쓴다.
const SCENES = { context: 0, subagents: 'orch', graph: 2, board: 3, viewer: 4, remote: 5 };
const [W, H, STEP, PER] = [1600, 1000, 16, 5]; // 16ms씩 5번 넘기고 한 장: 80ms(12.5fps)

// 배경. 여백 · 모서리 · 그림자 · 배경 화면의 자리는 예전 메인 그림에서 잰 값이다.
const WALLPAPER = process.env.WALLPAPER ?? '/System/Library/ExtensionKit/Extensions/NeptuneOneWallpaper.appex/Contents/Resources/TahoeLight.heic';
const [PAD, RADIUS] = [75, 18], [CW, CH] = [W + 2 * PAD, H + 2 * PAD];
const BGCOLORS = 96; // GIF의 256색 중 배경 몫. 나머지는 앱 화면이 쓴다

// 창 바탕의 투명 효과. 실제 앱은 창 뒤에 macOS 흐림(HudWindow)을 깔고 그 위에 --glass를 덮는다(apps/desktop의 appearance.ts).
// GLASS는 투명도 설정 31의 값이다. 흐림의 평균 밝기 TONE은 실제 앱 화면의 바탕색(21~22)에서 GLASS를 걷어 내 구했다. 배경 화면은 그 둘레로
// 밝고 어두움(LIGHT)과 색(TINT)만 조금 남긴다. 어두운 macOS 흐림이 밝은 배경을 눌러 어둡게 만드는 것을 따른다.
const GLASS = 0.876, BLUR = 40, SATURATE = 1.8, TONE = [58, 60, 64], LIGHT = 0.25, TINT = 0.35;

// 한 번 만드는 두 장(PNG). frame은 배경 화면 위에 그림자를 그리고 창 자리를 뚫은 것으로 장마다 창 위에 덮는다.
// material은 창 바로 뒤의 배경 화면이 macOS 흐림을 거친 모습으로, 녹화할 때 창 바탕에 깐다.
const FRAME = async (W, H, PAD, RADIUS, SCALE, BLUR, SATURATE, LIGHT, TINT, TONE) => {
  const wall = new Image(); wall.src = 'wall.png'; await wall.decode();
  const canvas = (w, h) => { const c = Object.assign(document.createElement('canvas'), { width: w, height: h }); return [c, c.getContext('2d')]; };
  const png = (c) => c.toDataURL().split(',')[1];
  const [c, g] = canvas(SCALE * (W + 2 * PAD), SCALE * (H + 2 * PAD));
  g.scale(SCALE, SCALE);
  const win = (d) => { g.beginPath(); g.roundRect(PAD + d, PAD + d, W - 2 * d, H - 2 * d, RADIUS - d); };
  g.drawImage(wall, -229, -450, 2050, 2050);
  // 그림자의 번짐과 내림은 좌표 배율을 따르지 않아 따로 곱한다
  g.save(); g.shadowColor = 'rgba(0,0,0,.72)'; g.shadowBlur = 42 * SCALE; g.shadowOffsetY = 17 * SCALE; win(0); g.fill(); g.restore();
  g.globalCompositeOperation = 'destination-out'; win(0); g.fill(); g.globalCompositeOperation = 'source-over';
  g.strokeStyle = 'rgba(0,0,0,.5)'; win(-0.5); g.stroke(); g.strokeStyle = 'rgba(255,255,255,.18)'; win(0.5); g.stroke(); // 창 테두리
  const [m, h] = canvas(W, H);
  h.filter = `blur(${BLUR}px) saturate(${SATURATE})`; h.drawImage(wall, -229 - PAD, -450 - PAD, 2050, 2050); h.filter = 'none';
  const img = h.getImageData(0, 0, W, H), d = img.data, luma = (i) => 0.2126 * d[i] + 0.7152 * d[i + 1] + 0.0722 * d[i + 2];
  let mean = 0; for (let i = 0; i < d.length; i += 4) mean += luma(i) / (W * H);
  for (let i = 0; i < d.length; i += 4) { const y = luma(i); for (let k = 0; k < 3; k++) d[i + k] = TONE[k] + LIGHT * (y - mean) + TINT * (d[i + k] - y); }
  h.putImageData(img, 0, 0);
  return { frame: png(c), material: png(m) };
};

// 시연 창 하나만 실제 크기로 놓은 페이지. 실·그래프 장식과 다른 시연은 싣지 않는다.
// ORCH는 weave.js 안에만 있어 startWeave()로 만든다. `.wv-stage`의 다섯째 창이 받으므로 앞의 넷은 감춘 자리다.
const css = ['fonts/pretendard', 'app', 'board', 'site'].map((n) => `<link rel="stylesheet" href="assets/${n}.css">`).join('');
const js = (...names) => names.map((n) => `<script src="assets/${n}.js"></script>`).join('');
const page = (orch) => `<!doctype html><html><head><meta charset="utf-8">${css}
<style>body{margin:0} .fit{width:${W}px;height:${H}px;aspect-ratio:auto;border:0;border-radius:0}
.app{background:linear-gradient(rgba(16,16,16,${GLASS}),rgba(16,16,16,${GLASS})),url(material.png)!important}${orch ? ' .shell{transform:none!important;transition:none!important}' : ''}</style></head>
<body>${orch ? '<div hidden><div class="app wv-stage"></div></div>'.repeat(4) : ''}<div class="fit"><div class="app${orch ? ' wv-stage' : ''}" id="win" style="width:${W}px;height:${H}px"></div></div>
${js('icons', 'board', 'graph', 'monitor', 'scenes', ...(orch ? ['weave'] : []))}
<script>document.documentElement.lang = KO ? 'ko' : 'en';
${orch ? 'window.fit = () => {}; window.watch = () => {}; startWeave();' : ''}</script></body></html>`;

// 메인 그림의 장면: 한 창에 다섯 하니스. 왼쪽은 Claude Code · Antigravity, 오른쪽은 Codex · OpenCode · Hermes다.
// 페이지 안에서 실행되며 시연(scenes.js)의 함수와 터미널 모습을 그대로 쓴다.
const MAIN = () => {
  const data = L('sample data', '예시 데이터'), guide = L('group booking guide', '단체 예매 안내문');
  const you = (h, t) => `<div class="you">${MARK[h]} ${t}</div>`;
  const pane = (id, h, state, name, pre, head = true) => group(`g${id}`, bar([dot(h, state, 14), name, 1]), term(id, h, 'harbor', head, pre), id === 't1');
  const stack = (...panes) => `<div class="split column">${panes.map(([x, grow = 1]) => `<div class="cell" style="flex-grow:${grow}">${x}</div>`).join('<div class="gl"></div>')}</div>`;
  const sessions = () => [['a', 'claude', 'done', T.fare, T.now, 'sel'], ['b', 'codex', 'running', T.refund, T.now], ['c', 'agy', 'running', T.seat, T.m(3)],
    ['d', 'opencode', 'done', data, T.m(7)], ['e', 'hermes', 'running', guide, T.m(10)]].map((x) => row(...x)).join('');
  return {
    html: () => app(side(projects(sessions(), more()), sessions().replaceAll(' sel', '')), WT, stage(cells(
      [stack(
        [pane('t1', 'claude', 'done', T.fare, past('claude', [
          ['you', L('Round-trip fares lose the child discount. Fix it.', '왕복 요금에서 어린이 할인이 빠져. 고쳐 줘.')],
          ['tool', 'Update', 'src/booking/fares.ts'],
          ['tool', 'Bash', 'pnpm test fares', L('18 passed', '18 passed')],
          ['say', L('The discount now applies to both legs. All 18 fare tests pass. Refunds still use the old total, so that is the next step.', '이제 두 편 모두 할인이 적용되고 요금 테스트 18개가 통과합니다. 환불은 아직 예전 합계를 쓰므로 다음에 고치면 됩니다.')],
          ['end', 'Worked for 1m 4s · done 2:05 PM'],
        ]))],
        [pane('t3', 'agy', 'running', T.seat, you('agy', L('Draw the seat map from the booking data.', '예매 데이터로 좌석 배치도를 그려 줘.'))
          + `<div class="an">▸ Thought for 4s, 312 tokens</div><div class="ag">${agy('Read', ['seats.ts', 'hold.ts'])}</div><div class="ag">${agy('Edit', ['SeatMap.tsx'])}</div>`
          + `<div class="ax">${L('The map shows each row with held and sold seats. Checking it against the seat tests.', '열마다 잡힌 좌석과 팔린 좌석을 그렸습니다. 좌석 테스트로 확인하겠습니다.')}</div>`)],
      )],
      [stack(
        [pane('t2', 'codex', 'running', T.refund, past('codex', [
          ['you', L('Pick up where Claude left off.', 'Claude가 하던 데서 이어서 해.')],
          ['say', L('Refunds still read the old total. Starting there.', '환불이 아직 예전 합계를 읽습니다. 거기부터 고치겠습니다.')],
        ]))],
        [pane('t4', 'opencode', 'done', data, you('opencode', L('Make sample trips for the seat map.', '좌석 배치도에 쓸 예시 운항을 만들어.'))
          + `<div>${did('opencode', 'Bash', 'python jobs/sample.py', L('40 trips written', '40 trips written'))}</div><div>${L('The sample trips are in data/trips.json.', '예시 운항은 data/trips.json에 넣었습니다.')}</div>`), 1.36],
        [pane('t5', 'hermes', 'running', guide, you('hermes', L('Write the group booking guide.', '단체 예매 안내문을 써 줘.'))
          + `<div class="htc">${calls([['Read', 'docs/booking.md']])}</div><div class="ans"><i>┊</i>  ${L('Parties of 10 or more book as a group. Writing the guide now.', '10명부터 단체 예매입니다. 안내문을 씁니다.')}</div>`, false), 0.74], // Hermes의 머리말은 칸보다 커서 대화를 시작하면 위로 넘어간 뒤다
      )],
    )), right('harbor', 'main', BTREE('M'), 2)),
    async run(s) {
      s.hide(); s.busy('#t2'); s.busy('#t5'); s.busy('#t3');
      await s.tool('#t3', 'Bash', 'pnpm test seats', '', 600000); // 마지막 줄은 돌고 있는 채로 둔다
    },
  };
};

// 페이지의 시계. 타이머 · rAF · CSS 애니메이션이 tick(ms)를 부를 때만 나아간다. 시각은 10:24로 고정한다.
const CLOCK = () => {
  const real = window.setTimeout.bind(window), RealDate = Date, base = new RealDate(2026, 11, 29, 10, 24).getTime();
  let now = 0, id = 0, frames = new Map();
  const timers = new Map(), born = new WeakMap();
  const add = (fn, ms, every) => (timers.set(++id, { fn, at: now + Math.max(1, ms || 0), every }), id);
  window.setTimeout = (fn, ms) => add(fn, ms); window.setInterval = (fn, ms) => add(fn, ms, Math.max(1, ms));
  window.clearTimeout = window.clearInterval = (i) => timers.delete(i);
  window.requestAnimationFrame = (fn) => (frames.set(++id, fn), id); window.cancelAnimationFrame = (i) => frames.delete(i);
  performance.now = () => now;
  window.Date = class extends RealDate { constructor(...a) { super(...(a.length ? a : [base + now])); } static now() { return base + now; } };
  const settle = () => new Promise((r) => real(r, 0));
  window.tick = async (ms) => {
    now += ms;
    for (const [i, t] of timers) if (t.at <= now) { if (t.every) t.at += t.every; else timers.delete(i); t.fn(); }
    const run = frames; frames = new Map(); run.forEach((fn) => fn(now)); await settle();
    for (const a of document.getAnimations()) {
      if (!born.has(a)) { born.set(a, now); a.pause(); }
      const t = now - born.get(a); if (t >= a.effect.getComputedTiming().endTime) a.finish(); else a.currentTime = t;
    }
  };
};

const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml', '.png': 'image/png', '.woff2': 'font/woff2' };
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'ergane-rec-'));
const server = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x'), p = decodeURIComponent(u.pathname);
  const file = p === '/wall.png' || p === '/material.png' ? `${tmp}${p}` : path.join(SITE, p);
  if (p !== '/rec.html' && !fs.existsSync(file)) return res.writeHead(404).end();
  res.writeHead(200, { 'content-type': TYPES[path.extname(p)] ?? 'application/octet-stream' });
  res.end(p === '/rec.html' ? page(u.searchParams.has('orch')) : fs.readFileSync(file));
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = async (ok, what) => { for (let i = 0; !(await ok()); i++) { if (i > 200) throw new Error(what); await sleep(50); } };

// 화면 없는 Chrome이 켜진 지 30초쯤에 종료되는 맥이 있다. 그래서 장면마다 새로 띄우고, 긴 장면은 20초마다 다시 띄워 찍던 장까지 시계만 넘긴다.
async function browser(url, scale = 1, ready = 'typeof HERO === "object"') {
  const profile = fs.mkdtempSync(`${tmp}/profile-`);
  const chrome = spawn(CHROME, ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${profile}`, '--hide-scrollbars', '--force-color-profile=srgb', '--no-first-run', 'about:blank'], { stdio: 'ignore' });
  const gone = new Promise((r) => chrome.once('exit', r));
  const portFile = `${profile}/DevToolsActivePort`;
  await until(() => fs.existsSync(portFile), 'Chrome이 뜨지 않았다');
  const port = fs.readFileSync(portFile, 'utf8').split('\n')[0];
  const target = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()).find((t) => t.type === 'page');
  const ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((r) => { ws.onopen = r; });
  let seq = 0; const waiting = new Map(), errors = [];
  ws.onmessage = ({ data }) => {
    const m = JSON.parse(data);
    if (m.method === 'Runtime.exceptionThrown') errors.push(m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text);
    waiting.get(m.id)?.[0](m); waiting.delete(m.id);
  };
  ws.onclose = () => waiting.forEach(([, fail]) => fail(new Error('Chrome이 도중에 꺼졌다')));
  const send = (method, params = {}) => new Promise((res, rej) => { waiting.set(++seq, [(m) => (m.error ? rej(new Error(`${method}: ${m.error.message}`)) : res(m.result)), rej]); ws.send(JSON.stringify({ id: seq, method, params })); });
  const run = async (expression) => { const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true }); if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text); return r.result.value; };
  await send('Page.enable'); await send('Runtime.enable');
  await send('Emulation.setDeviceMetricsOverride', { width: W, height: H, deviceScaleFactor: scale, mobile: false });
  await send('Page.addScriptToEvaluateOnNewDocument', { source: `(${CLOCK})()` });
  await send('Page.navigate', { url });
  await until(() => run(`document.readyState === "complete" && ${ready}`).catch(() => false), '페이지가 열리지 않았다');
  await run('document.fonts.ready.then(() => 1)');
  return { born: Date.now(), send, run, errors, close: async () => { ws.close(); chrome.kill(); await gone; } };
}

// 장면 하나를 열고 n장째까지 시계만 넘긴다.
async function open(lang, scene, n, scale) {
  const orch = scene === 'orch';
  const b = await browser(`http://127.0.0.1:${server.address().port}/rec.html?lang=${lang}${orch ? '&orch' : ''}`, scale);
  // ORCH의 확대(s.cam)는 끈다. 창 전체를 담고, 화면을 옮기느라 쉬던 시간도 없앤다
  await b.run(`(async () => {
    const el = document.getElementById('win'), done = () => (window.over = true); window.over = false;
    if (${orch}) {
      const st = el.stage, api = st.api.bind(st);
      st.api = (me) => Object.assign(api(me), { cam: async () => {} });
      st.onEnd = done; st.start();
    } else new Stage(el, ${scene === 'main' ? `(${MAIN})()` : `HERO[${JSON.stringify(scene)}]`}, done).start();
    for (let k = 0; k < ${n * PER}; k++) await tick(${STEP});
  })()`);
  return b;
}

const ffmpeg = (...args) => execFileSync('ffmpeg', ['-v', 'error', '-y', ...args], { stdio: 'inherit' });

// 배경은 한 번만 만들어 모든 장면이 같이 쓴다. 색을 흩뿌려(dither) 띠를 없앤다. 장마다 새로 흩뿌리지 않아 장 사이에 떨리지 않는다.
async function background() {
  execFileSync('sips', ['-s', 'format', 'png', '-m', '/System/Library/ColorSync/Profiles/sRGB Profile.icc', '-z', '4100', '4100', WALLPAPER, '--out', `${tmp}/wall.png`], { stdio: 'ignore' });
  const b = await browser(`http://127.0.0.1:${server.address().port}/rec.html?lang=en`);
  try {
    for (const [scale, suffix] of [[2, '2x'], [1, '']]) {
      const made = await b.run(`(${FRAME})(${[W, H, PAD, RADIUS, scale, BLUR, SATURATE, LIGHT, TINT]}, [${TONE}])`);
      for (const [name, data] of Object.entries(made)) fs.writeFileSync(`${tmp}/${name}${suffix}.png`, Buffer.from(data, 'base64'));
    }
  } finally { await b.close(); }
  ffmpeg('-i', `${tmp}/frame.png`, '-filter_complex', `[0:v]split[f][m];color=black:s=${CW}x${CH}:d=1:r=1,format=rgba[k];[k][f]overlay=format=rgb,format=rgb24,split[a][b];`
    + `[a]palettegen=max_colors=${BGCOLORS},split[p][pal];[b][p]paletteuse=dither=sierra2_4a,format=rgb24[c];[m]alphaextract[al];[c][al]alphamerge[bg]`,
  '-map', '[bg]', '-frames:v', '1', `${tmp}/bg.png`, '-map', '[pal]', '-frames:v', '1', `${tmp}/bgpal.png`);
}

// 창 화면들에 배경을 덮어 GIF로 만든다. 앱 화면의 색은 덮은 뒤의 창 부분에서 따로 뽑아 배경 색과 합친다.
// 상태 점, 캐릭터, 아이콘 같은 강조색은 칠한 넓이가 작아 넓이로 고르는 팔레트에서 빠지고 비슷한 색으로 바뀐다.
// 여덟 장에 한 장씩 훑어 선명한 색을 많이 쓴 순서로, 서로 다른 것만 골라 팔레트에 그대로 넣는다.
const ACCENTS = 48;
function accents(list, file) {
  const raw = execFileSync('ffmpeg', ['-v', 'error', '-f', 'concat', '-safe', '0', '-i', list, '-vf', "select='not(mod(n,8))'", '-fps_mode', 'vfr', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-'], { maxBuffer: 2 ** 31 });
  const count = new Map();
  for (let i = 0; i < raw.length; i += 3) {
    if (Math.max(raw[i], raw[i + 1], raw[i + 2]) - Math.min(raw[i], raw[i + 1], raw[i + 2]) < 70) continue;
    const k = raw.readUIntBE(i, 3); count.set(k, (count.get(k) ?? 0) + 1);
  }
  const kept = [];
  for (const [k, n] of [...count].sort((a, b) => b[1] - a[1])) {
    if (kept.length === ACCENTS || n < 40) break;
    const c = [k >> 16, (k >> 8) & 255, k & 255];
    if (kept.every((o) => o.some((v, i) => Math.abs(v - c[i]) > 20))) kept.push(c);
  }
  // 3×16 크기의 PPM. 남는 칸은 첫 색으로 채운다.
  fs.writeFileSync(file, Buffer.concat([Buffer.from(`P6 ${ACCENTS / 16} 16 255\n`), Buffer.from(Array.from({ length: ACCENTS }, (_, i) => kept[i] ?? kept[0] ?? [0, 0, 0]).flat())]));
}

function encode(shots, dir, out) { // shots: [파일, ms]
  const list = `${dir}/list.txt`;
  fs.writeFileSync(list, shots.map(([f, ms]) => `file '${f}'\nduration ${ms / 1000}\n`).join(''));
  accents(list, `${dir}/accents.ppm`);
  // 마지막 장의 길이는 -final_delay(1/100초)가 정한다. 목록에 한 번 더 넣으면 끝 멈춤이 두 배가 된다.
  ffmpeg('-f', 'concat', '-safe', '0', '-i', list, '-i', `${tmp}/bg.png`, '-i', `${tmp}/bgpal.png`, '-i', `${dir}/accents.ppm`, '-filter_complex',
    `[0:v]format=rgb24,pad=${CW}:${CH}:${PAD}:${PAD}[p];[p][1:v]overlay=format=rgb,split[a][b];[a]crop=${W}:${H}:${PAD}:${PAD},palettegen=stats_mode=full:max_colors=${255 - BGCOLORS - ACCENTS},format=bgra[app];`
    + '[2:v]format=bgra[back];[3:v]format=bgra[accent];[accent][app][back]hstack=inputs=3,palettegen=max_colors=256[pal];[b][pal]paletteuse=dither=none:diff_mode=rectangle',
    '-fps_mode', 'vfr', '-final_delay', String(shots.at(-1)[1] / 10), '-loop', '0', out);
}

// 메인 그림: MAIN 장면이 7초 돈 때를 두 배 크기로 한 장 찍어 배경을 덮는다
async function hero(lang, suffix) {
  const b = await open(lang, 'main', 88, 2), shot = `${tmp}/hero${suffix}.png`, out = `${OUT}/hero${suffix}.png`;
  try {
    fs.writeFileSync(shot, Buffer.from((await b.send('Page.captureScreenshot', { format: 'png' })).data, 'base64'));
    if (b.errors.length) throw new Error(b.errors.join('\n'));
  } finally { await b.close(); }
  ffmpeg('-i', shot, '-i', `${tmp}/frame2x.png`, '-filter_complex', `[0:v]format=rgb24,pad=${2 * CW}:${2 * CH}:${2 * PAD}:${2 * PAD}[p];[p][1:v]overlay=format=rgb,format=rgb24`,
    '-frames:v', '1', '-update', '1', '-compression_level', '9', '-pred', 'mixed', out);
  console.log(`${out}: ${(fs.statSync(out).size / 1e6).toFixed(2)} MB`);
}

const only = process.argv.slice(2);
try {
  await background();
  for (const [lang, suffix] of [['en', ''], ['ko', '.ko']]) {
    if (!only.length || only.includes('hero')) await hero(lang, suffix);
    for (const [name, scene] of Object.entries(SCENES)) {
      if (only.length && !only.includes(name)) continue;
      const dir = fs.mkdtempSync(`${tmp}/shots-`), shots = []; // [파일, ms]
      let b = await open(lang, scene, 0), prev;
      try {
        for (let n = 0; ; n++) {
          if (Date.now() - b.born > 20000) { await b.close(); b = await open(lang, scene, n); }
          if (await b.run(`(async () => { for (let k = 0; k < ${PER}; k++) await tick(${STEP}); await document.fonts.ready; return window.over; })()`)) break;
          if (n > 1500) throw new Error(`장면 ${name}이 끝나지 않는다`);
          const png = Buffer.from((await b.send('Page.captureScreenshot', { format: 'png', optimizeForSpeed: true })).data, 'base64');
          if (prev?.equals(png)) shots.at(-1)[1] += STEP * PER;
          else { const f = `${dir}/${String(shots.length).padStart(5, '0')}.png`; fs.writeFileSync(f, png); shots.push([f, STEP * PER]); prev = png; }
        }
        if (b.errors.length) throw new Error(b.errors.join('\n'));
      } finally { await b.close(); }
      const out = `${OUT}/feature-${name}${suffix}.gif`;
      encode(shots, dir, out);
      console.log(`${out}: ${(fs.statSync(out).size / 1e6).toFixed(2)} MB, ${(shots.reduce((a, s) => a + s[1], 0) / 1000).toFixed(1)}s`);
    }
  }
} finally {
  server.close();
  fs.rmSync(tmp, { recursive: true, force: true, maxRetries: 5 });
}
