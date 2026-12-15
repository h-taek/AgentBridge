// 도는 세션을 빈 화면에 다시 붙일 수 있는지 잰다 (0.5.0 4단계, B-2 닫기 확인).
//   전제: 세 하니스는 대체 화면을 쓰는 전체 화면 TUI다. 크기 변경 신호를 받으면 전체를 다시 그린다면,
//         새 탭의 빈 터미널에 붙이고 크기만 주면 화면이 복원된다 — replay.log 재생이 필요 없다.
// 사용: node scripts/probe-reattach-repaint.mjs <claude|codex|agy> [첫턴대기초]
// 판정: 첫 턴이 끝나 화면이 정적인 상태에서 resize 한 번. 그 뒤 들어온 바이트만으로 화면이 복원되는가
//       (직전 턴의 답 ALPHA와 입력줄이 그 안에 있는가).
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
const require = createRequire(new URL('../apps/extension/package.json', import.meta.url));
const pty = require('node-pty');

const [harness, w1Raw] = process.argv.slice(2);
const wait1 = Number(w1Raw) || 45;
const P1 = 'Reply with exactly the word ALPHA and nothing else. Do not use any tools.';
const SPEC = { claude: ['claude', [P1]], codex: ['codex', [P1]], agy: ['agy', ['-i', P1]] };
if (!SPEC[harness]) { console.error('harness: claude|codex|agy'); process.exit(2); }

const cwd = fileURLToPath(new URL('../', import.meta.url));
const p = pty.spawn(SPEC[harness][0], SPEC[harness][1], {
  name: 'xterm-256color', cols: 100, rows: 32, cwd, env: process.env,
});
let buf = '';
p.onData((d) => {
  buf += d;
  for (const m of d.matchAll(/\x1b\[\?(\d+)\$p/g)) p.write(`\x1b[?${m[1]};2$y`);
  if (/\x1b\[0?c/.test(d)) p.write('\x1b[?1;2c');
  if (/\x1b\[>0?c/.test(d)) p.write('\x1b[>0;276;0c');
  if (/\x1b\[6n/.test(d)) p.write('\x1b[1;1R');
});
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const clean = (s) => s
  .replace(/\x1b\][0-9]+;[^\x07\x1b]*(\x07|\x1b\\)/g, '')
  .replace(/\x1b[PX^_][\s\S]*?\x1b\\/g, '')
  .replace(/\x1b\[[0-9;?=><!$"' ]*[a-zA-Z@`{|}~]/g, '')
  .replace(/\x1b[()][AB012]/g, '').replace(/\x1b[=>ME78]/g, '')
  .replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/g, '');

(async () => {
  await sleep(wait1 * 1000);
  const altScreen = /\x1b\[\?1049h/.test(buf);
  // 화면이 정적인지 먼저 본다 — 3초 동안 새 바이트가 없으면 정적.
  const before = buf.length;
  await sleep(3000);
  const idle = buf.length - before;

  const mark = buf.length;
  p.resize(96, 30);              // 새 탭에 붙은 순간의 크기 전달 한 번
  await sleep(4000);
  const painted = clean(buf.slice(mark));

  console.log(`===== ${harness} =====`);
  console.log(`altScreen=${altScreen} idleBytes(3s)=${idle} repaintBytes=${buf.length - mark}`);
  console.log(`ALPHA in repaint = ${/ALPHA/.test(painted)}`);
  console.log('-- repaint 화면 --');
  console.log(painted.split('\n').map((l) => l.replace(/\s+$/, '')).filter(Boolean).slice(-20).join('\n'));
  try { p.kill(); } catch {}
  process.exit(0);
})();
