// 서브에 입력을 넣는 두 경로를 잰다 (0.5.0 4단계 관문, B-6/B-8).
//   1. 첫 프롬프트 — 기동 인자로 주면 대화형으로 남은 채 그 턴이 도는가
//   2. 추가 지침  — 도는 세션의 PTY에 문자열 + \r를 써넣으면 그 턴이 도는가
// 사용: node scripts/probe-subagent-input.mjs <claude|codex|agy> [초1] [초2] [raw|paste|slow]
// 판정: 화면에 ALPHA(첫 프롬프트 응답)와 BETA(추가 지침 응답)가 둘 다 있으면 통과.
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
const require = createRequire(new URL('../apps/extension/package.json', import.meta.url));
const pty = require('node-pty');

const [harness, w1Raw, w2Raw, modeRaw] = process.argv.slice(2);
const mode = modeRaw || 'paste'; // 실측에서 셋 다 통과한 방식이 기본
const wait1 = Number(w1Raw) || 45;   // 첫 프롬프트가 끝나기를 기다리는 시간
const wait2 = Number(w2Raw) || 45;   // 추가 지침이 끝나기를 기다리는 시간

const P1 = 'Reply with exactly the word ALPHA and nothing else. Do not use any tools.';
const P2 = 'Reply with exactly the word BETA and nothing else. Do not use any tools.';

const SPEC = {
  claude: { cmd: 'claude', args: [P1] },
  codex:  { cmd: 'codex',  args: [P1] },
  agy:    { cmd: 'agy',    args: ['-i', P1] },
};
const spec = SPEC[harness];
if (!spec) { console.error('harness: claude|codex|agy'); process.exit(2); }

const cwd = fileURLToPath(new URL('../', import.meta.url)); // pathname은 공백이 %20으로 남아 chdir이 조용히 실패한다
const p = pty.spawn(spec.cmd, spec.args, {
  name: 'xterm-256color', cols: 100, rows: 32, cwd,
  env: Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^CLAUDE(_|CODE)/.test(k))),
});

let buf = '';
let mark1 = 0;
p.onData((d) => {
  buf += d;
  for (const m of d.matchAll(/\x1b\[\?(\d+)\$p/g)) p.write(`\x1b[?${m[1]};2$y`);
  if (/\x1b\[0?c/.test(d)) p.write('\x1b[?1;2c');
  if (/\x1b\[>0?c/.test(d)) p.write('\x1b[>0;276;0c');
  if (/\x1b\[>0q/.test(d)) p.write('\x1b P>|probe\x1b\\');
  if (/\x1b\[6n/.test(d)) p.write('\x1b[1;1R');
});

const clean = (s) => s
  .replace(/\x1b\][0-9]+;[^\x07\x1b]*(\x07|\x1b\\)/g, '')
  .replace(/\x1b[PX^_][\s\S]*?\x1b\\/g, '')
  .replace(/\x1b\[[0-9;?=><!$"' ]*[a-zA-Z@`{|}~]/g, '')
  .replace(/\x1b[()][AB012]/g, '').replace(/\x1b[=>ME78]/g, '')
  .replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/g, '');

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

(async () => {
  await sleep(wait1 * 1000);
  mark1 = buf.length;
  const phase1 = clean(buf);
  // 추가 지침. raw는 평문 즉시 쓰기(agy가 버린다), paste는 괄호 붙여넣기, slow는 한 글자씩.
  if (mode === 'paste') p.write('\x1b[200~' + P2 + '\x1b[201~');
  else if (mode === 'slow') { for (const ch of P2) { p.write(ch); await sleep(15); } }
  else p.write(P2);
  await sleep(1500);
  p.write('\r');
  await sleep(wait2 * 1000);

  const phase2 = clean(buf.slice(mark1));
  const line = (s, re) => s.split('\n').map((l) => l.replace(/\s+$/, '')).filter((l) => re.test(l));
  console.log(`===== ${harness} / ${mode} =====`);
  console.log(`bytes=${buf.length} phase1=${mark1} phase2=${buf.length - mark1}`);
  console.log('-- ALPHA in phase1:', line(phase1, /ALPHA/).slice(-3).join(' | ') || '(none)');
  console.log('-- BETA in phase2 :', line(phase2, /BETA/).slice(-3).join(' | ') || '(none)');
  console.log('-- phase2 tail --');
  console.log(phase2.split('\n').map((l) => l.replace(/\s+$/, '')).filter(Boolean).slice(-25).join('\n'));
  try { p.kill(); } catch {}
  process.exit(0);
})();
