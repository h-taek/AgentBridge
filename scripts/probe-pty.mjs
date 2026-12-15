// 최소 PTY 하네스 — TUI 에이전트를 띄우고 터미널 질의에 응답한 뒤 화면 텍스트를 덤프한다.
// 사용: node scripts/probe-pty.mjs <cwd> <seconds> <cmd> [args...]
//       PROBE_KEYS=$'2\r' 를 주면 6초 뒤 키를 보내 선행 프롬프트(업데이트 안내 등)를 통과한다.
// 배경: agy가 DECRQM 질의 응답을 기다려 script(1)로는 캡처가 안 된다 — research/02 §3.2.
import { createRequire } from 'node:module';
const require = createRequire(new URL('../apps/extension/package.json', import.meta.url));  // node-pty는 extension 의존성(pnpm 심링크)
const pty = require('node-pty');

const [cwd, secsRaw, cmd, ...args] = process.argv.slice(2);
const secs = Number(secsRaw) || 20;

const p = pty.spawn(cmd, args, {
  name: 'xterm-256color',
  cols: 100,
  rows: 32,
  cwd,
  env: Object.fromEntries(
    Object.entries(process.env).filter(([k]) => !/^CLAUDE(_|CODE)/.test(k))
  ),
});

let buf = '';
p.onData((d) => {
  buf += d;
  // DECRQM 질의(\e[?<n>$p) → "reset(2)"으로 응답
  for (const m of d.matchAll(/\x1b\[\?(\d+)\$p/g)) p.write(`\x1b[?${m[1]};2$y`);
  // DA1 (\e[c 또는 \e[0c) → VT100 with AVO
  if (/\x1b\[0?c/.test(d)) p.write('\x1b[?1;2c');
  // DA2 (\e[>c) → xterm 유사
  if (/\x1b\[>0?c/.test(d)) p.write('\x1b[>0;276;0c');
  // XTVERSION (\e[>0q)
  if (/\x1b\[>0q/.test(d)) p.write('\x1b P>|probe\x1b\\');
  // CPR (\e[6n)
  if (/\x1b\[6n/.test(d)) p.write('\x1b[1;1R');
});

// PROBE_KEYS가 있으면 6초 뒤 키 입력 전송 (업데이트 안내 등 선행 프롬프트 통과용)
if (process.env.PROBE_KEYS) setTimeout(() => p.write(process.env.PROBE_KEYS), 6000);

setTimeout(() => {
  const text = buf
    .replace(/\x1b\][0-9]+;[^\x07\x1b]*(\x07|\x1b\\)/g, '')
    .replace(/\x1b[PX^_][\s\S]*?\x1b\\/g, '')
    .replace(/\x1b\[[0-9;?=><!$"' ]*[a-zA-Z@`{|}~]/g, '')
    .replace(/\x1b[()][AB012]/g, '')
    .replace(/\x1b[=>ME78]/g, '')
    .replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/g, '');
  console.log('===== BYTES:', buf.length, '=====');
  console.log(text.split('\n').map((l) => l.replace(/\s+$/, '')).filter(Boolean).join('\n'));
  try { p.kill(); } catch {}
  process.exit(0);
}, secs * 1000);
