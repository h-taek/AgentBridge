// 출력 정적 구간 실측 하네스 (0.5.0 2단계 W2) — PTY 출력이 끊긴 최대 구간을 잰다.
// 상태 표시의 "모름" 판정이 이 값에 걸려 있다. 진행 중인 턴에서 정상적으로 몇 초까지
// 조용해지는지 알아야 임계를 정할 수 있다.
//
// 사용: node scripts/probe-pty-gap.mjs <cwd> <seconds> <cmd> [args...]
//   PROBE_SCRIPT='[{"afterMs":8000,"keys":"질문\r","turn":true}]'  입력 스케줄
//   turn:true인 항목을 보낸 시각이 턴 시작이다. 없으면 첫 항목이 턴 시작.
//
// 터미널 질의 응답부는 pty-probe.mjs와 같다(agy가 DECRQM 응답을 기다린다 — research/02 §3.2).
import { createRequire } from 'node:module';
const require = createRequire(new URL('../apps/extension/package.json', import.meta.url));
const pty = require('node-pty');

const [cwd, secsRaw, cmd, ...args] = process.argv.slice(2);
const secs = Number(secsRaw) || 60;
const script = JSON.parse(process.env.PROBE_SCRIPT || '[]');

const p = pty.spawn(cmd, args, {
  name: 'xterm-256color',
  cols: 100,
  rows: 32,
  cwd,
  env: Object.fromEntries(
    Object.entries(process.env).filter(([k]) => !/^CLAUDE(_|CODE)/.test(k)),
  ),
});

const t0 = Date.now();
const chunks = []; // { at, len }
let turnStart = null;

let raw = '';
p.onData((d) => {
  raw += d;
  chunks.push({ at: Date.now(), len: d.length });
  for (const m of d.matchAll(/\x1b\[\?(\d+)\$p/g)) p.write(`\x1b[?${m[1]};2$y`);
  if (/\x1b\[0?c/.test(d)) p.write('\x1b[?1;2c');
  if (/\x1b\[>0?c/.test(d)) p.write('\x1b[>0;276;0c');
  if (/\x1b\[>0q/.test(d)) p.write('\x1bP>|probe\x1b\\');
  if (/\x1b\[6n/.test(d)) p.write('\x1b[1;1R');
});

for (const step of script) {
  setTimeout(() => {
    if (turnStart === null && (step.turn || !script.some((x) => x.turn))) turnStart = Date.now();
    p.write(step.keys);
  }, step.afterMs);
}

setTimeout(() => {
  const base = turnStart ?? t0;
  const after = chunks.filter((c) => c.at >= base);
  const gaps = [];
  let prev = base;
  for (const c of after) {
    gaps.push({ ms: c.at - prev, atSec: ((prev - base) / 1000).toFixed(1) });
    prev = c.at;
  }
  gaps.push({ ms: Date.now() - prev, atSec: ((prev - base) / 1000).toFixed(1), tail: true });
  const sorted = [...gaps].sort((a, b) => b.ms - a.ms);

  // 1초 버킷 타임라인 — 출력이 있었으면 '#', 없었으면 '.'
  const span = Math.ceil((Date.now() - base) / 1000);
  const buckets = Array(span).fill('.');
  for (const c of after) {
    const i = Math.floor((c.at - base) / 1000);
    if (i >= 0 && i < span) buckets[i] = '#';
  }

  console.log(`turn base: +${((base - t0) / 1000).toFixed(1)}s, 관측 ${span}s`);
  console.log(`청크 ${after.length}개, 바이트 ${after.reduce((s, c) => s + c.len, 0)}`);
  console.log(`최대 공백 ${sorted[0]?.ms ?? 0}ms (턴 시작 +${sorted[0]?.atSec ?? 0}s)${sorted[0]?.tail ? ' — 관측 종료까지 이어진 꼬리' : ''}`);
  console.log('상위 공백:', sorted.slice(0, 5).map((g) => `${g.ms}ms@+${g.atSec}s${g.tail ? '(꼬리)' : ''}`).join(', '));
  console.log('타임라인(1s):');
  console.log(buckets.join(''));
  // 화면 덤프 — 프롬프트가 실제로 제출됐는지, 답이 왔는지 눈으로 확인하는 용도.
  const text = raw
    .replace(/\x1b\][0-9]+;[^\x07\x1b]*(\x07|\x1b\\)/g, '')
    .replace(/\x1b[PX^_][\s\S]*?\x1b\\/g, '')
    .replace(/\x1b\[[0-9;?=><!$"' ]*[a-zA-Z@`{|}~]/g, '')
    .replace(/\x1b[()][AB012]/g, '')
    .replace(/\x1b[=>ME78]/g, '')
    .replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/g, '');
  // agy처럼 캐리지 리턴으로 같은 줄을 덮어쓰는 UI는 \n만으로 안 갈린다. 둘 다 경계로 본다.
  // 스피너 프레임(점자 문자만 남은 조각)은 버린다.
  const segs = text
    .split(/[\r\n]+/)
    .map((l) => l.replace(/\s+/g, ' ').trim())
    .filter((l) => l && !/^[\u2800-\u28ff\s.·]+$/.test(l));
  console.log('--- 화면 조각(마지막 25) ---');
  console.log(segs.slice(-25).join('\n'));
  try { p.kill(); } catch {}
  process.exit(0);
}, secs * 1000);
