// Open Graph 대표 이미지(1200x630)를 브랜드 자산과 웹 폰트로 생성한다: node apps/site/scripts/build-og.mjs
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';

const CHROME = process.env.CHROME ?? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const SITE = path.resolve(new URL('../public', import.meta.url).pathname);
const [W, H] = [1200, 630];

const html = (lang) => {
  const ko = lang === 'ko';
  return `<!doctype html><html lang="${lang}"><head><meta charset="utf-8">
<link rel="stylesheet" href="/assets/fonts/pretendard.css">
<style>
@font-face { font-family: Bricolage; src: url(/assets/fonts/bricolage.woff2); font-weight: 300 800; }
* { box-sizing: border-box; margin: 0; padding: 0; }
body {
  width: ${W}px; height: ${H}px; overflow: hidden;
  background: radial-gradient(circle at 86% 18%, rgba(38, 58, 110, 0.14), transparent 52%), #e4e8f1;
  color: #0b0c11;
  font-family: Bricolage, "Pretendard Variable", Pretendard, sans-serif;
  display: grid; grid-template-columns: 420px 1fr; align-items: center;
  padding: 56px 68px 56px 40px; gap: 28px; position: relative;
}
.fig { display: flex; align-items: center; justify-content: center; height: 100%; }
.fig img { width: 410px; height: 410px; object-fit: contain; }
.copy { display: flex; flex-direction: column; gap: 20px; }
.brand { display: inline-flex; align-items: center; gap: 12px; font-size: 26px; font-weight: 750; letter-spacing: -0.025em; color: #263a6e; }
.brand img { width: 34px; height: 34px; border-radius: 8px; }
h1 { font-size: ${ko ? '60px' : '66px'}; line-height: ${ko ? '1.12' : '1.02'}; font-weight: 780; letter-spacing: ${ko ? '-0.045em' : '-0.035em'}; word-break: keep-all; }
.sub { font-size: ${ko ? '23px' : '24px'}; line-height: 1.5; color: #3d4457; font-weight: 450; word-break: keep-all; }
.pills { display: flex; flex-wrap: wrap; gap: 10px; margin-top: 8px; }
.pills span { padding: 8px 14px; border-radius: 999px; background: rgba(11, 12, 17, 0.06); border: 1px solid rgba(11, 12, 17, 0.12); font-size: 16px; font-weight: 600; color: #1a1f2c; }
.foot { position: absolute; right: 68px; bottom: 38px; font-size: 18px; font-weight: 650; color: #263a6e; letter-spacing: -0.01em; }
.rule { position: absolute; left: 68px; right: 68px; bottom: 0; height: 8px; background: #263a6e; }
</style></head><body>
<div class="fig"><img src="/assets/figure.svg" alt=""></div>
<div class="copy">
  <div class="brand"><img src="/assets/brand/icon-dark.png" alt="">Ergane</div>
  <h1>${ko ? '여러 에이전트,<br>하나의 흐름' : 'Many agents,<br>one thread'}</h1>
  <p class="sub">${ko ? '공유 컨텍스트, 메모리, 코드 그래프, 멀티 에이전트 오케스트레이션' : 'Open-source AI coding agent workspace with shared context, memory, and orchestration.'}</p>
  <div class="pills"><span>Claude Code</span><span>Codex</span><span>Antigravity</span><span>OpenCode</span><span>Hermes</span></div>
</div>
<div class="foot">ergane.work</div>
<div class="rule"></div>
</body></html>`;
};

const TYPES = { '.svg': 'image/svg+xml', '.png': 'image/png', '.css': 'text/css', '.woff2': 'font/woff2' };
const server = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  if (u.pathname === '/og') { res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' }); res.end(html(u.searchParams.get('lang') || 'en')); return; }
  const f = path.join(SITE, decodeURIComponent(u.pathname));
  if (!fs.existsSync(f)) return res.writeHead(404).end();
  res.writeHead(200, { 'content-type': TYPES[path.extname(f)] || 'application/octet-stream' });
  res.end(fs.readFileSync(f));
});

await new Promise((r) => server.listen(0, '127.0.0.1', r));
const port = server.address().port;
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'ergane-og-'));
const chrome = spawn(CHROME, ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${tmp}`, '--hide-scrollbars', '--force-color-profile=srgb', '--no-first-run', 'about:blank'], { stdio: 'ignore' });
const gone = new Promise((r) => chrome.once('exit', r));
const portFile = path.join(tmp, 'DevToolsActivePort');
for (let i = 0; !fs.existsSync(portFile); i++) await new Promise((r) => setTimeout(r, 50));
const cport = fs.readFileSync(portFile, 'utf8').split('\n')[0];
const target = (await (await fetch(`http://127.0.0.1:${cport}/json/list`)).json()).find((t) => t.type === 'page');
const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((r) => { ws.onopen = r; });
let seq = 0; const wait = new Map();
ws.onmessage = ({ data }) => { const m = JSON.parse(data); wait.get(m.id)?.(m); wait.delete(m.id); };
const send = (method, params = {}) => new Promise((res) => { wait.set(++seq, (m) => res(m.result)); ws.send(JSON.stringify({ id: seq, method, params })); });

try {
  await send('Page.enable'); await send('Runtime.enable');
  await send('Emulation.setDeviceMetricsOverride', { width: W, height: H, deviceScaleFactor: 1, mobile: false });
  for (const [lang, name] of [['en', 'og-image.png'], ['ko', 'og-image-ko.png']]) {
    await send('Page.navigate', { url: `http://127.0.0.1:${port}/og?lang=${lang}` });
    for (let i = 0; i < 60; i++) {
      const ok = (await send('Runtime.evaluate', { expression: 'document.readyState==="complete"', returnByValue: true })).result?.value;
      if (ok) break;
      await new Promise((r) => setTimeout(r, 50));
    }
    await send('Runtime.evaluate', { expression: 'document.fonts.ready.then(()=>Promise.all([...document.images].map(i=>i.decode().catch(()=>{}))))', awaitPromise: true });
    const { data } = await send('Page.captureScreenshot', { format: 'png' });
    const out = path.join(SITE, 'assets', name);
    fs.writeFileSync(out, Buffer.from(data, 'base64'));
    console.log(`${out}: ${(fs.statSync(out).size / 1024).toFixed(1)} KB`);
  }
} finally {
  ws.close(); chrome.kill(); await gone; server.close();
  fs.rmSync(tmp, { recursive: true, force: true, maxRetries: 5 });
}
