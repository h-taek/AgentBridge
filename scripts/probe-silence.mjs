#!/usr/bin/env node
// 출력 정적 구간 실측 — 앱이 쓰는 신호 그대로 (0.5.0 W2, SILENCE_MS 확정용).
//
// pty-gap-probe.mjs는 CLI를 자기 PTY로 띄워 청크 간격을 쟀다. 그 하네스로는 agy의 턴 경계를
// 화면으로 확인할 수 없어 값을 못 냈다(research 08 §3). 이 스크립트는 반대로, 사용자가 앱에서
// 평소처럼 세션을 굴리는 동안 저장소를 밖에서 폴링한다. 세는 값이 제품 판정의 입력 자체다.
//
//   replay.log mtime      — 마지막 PTY 출력 시각
//   turn-start.json  .at  — 턴 시작
//   turn-signal.json .at  — 턴 종료
//
// 턴 구간 [start, end] 안으로 잘린 출력 간격만 집계하므로, 턴이 끝난 뒤의 유휴 공백이
// 섞이지 않는다. 종료 직전 침묵(마지막 출력 → 턴 종료)도 구간에 포함해 함께 센다.
//
// 사용법:  node scripts/probe-silence.mjs [관측초]
//          관측초를 안 주면 Ctrl+C 할 때까지 돈다. 요약은 끝날 때 한 번 찍는다.

import { promises as fs } from 'fs';
import { homedir } from 'os';
import { join } from 'path';

const ROOT = join(homedir(), 'agentbridge', 'workspaces');
const POLL_MS = 200;
const RESCAN_MS = 2000;

// 관측한 사건을 한 줄씩 바로 적는다. 프로세스가 중간에 죽어도 값이 남고, report 모드가
// 그 파일만 읽어 같은 요약을 낸다 — 관측과 집계를 나누는 이유가 그것이다.
const JOURNAL = process.env.SILENCE_PROBE_JOURNAL || '/tmp/silence-probe-events.jsonl';
const mode = process.argv[2] === 'report' ? 'report' : 'watch';
const runFor = mode === 'watch' ? Number(process.argv[2]) || 0 : 0;
// 관측 시작 전에 이미 있던 신호 파일은 지난 턴의 잔재다. 값만 기억하고 턴으로는 세지 않는다.
const startedAt = Date.now();

/** @type {Map<string, {label: string, agent: string, replay: number[], turns: {at: number, kind: 'start'|'end'}[], lastReplay?: number, lastStart?: number, lastEnd?: number}>} */
const sessions = new Map();

import { appendFileSync, readFileSync } from 'fs';

function journal(rec) {
  try {
    appendFileSync(JOURNAL, JSON.stringify(rec) + '\n');
  } catch {
    /* best-effort */
  }
}

async function readAt(path) {
  try {
    const obj = JSON.parse(await fs.readFile(path, 'utf8'));
    return typeof obj.at === 'number' ? { at: obj.at, agent: obj.agent || '' } : undefined;
  } catch {
    return undefined;
  }
}

async function scan() {
  let workspaces;
  try {
    workspaces = await fs.readdir(ROOT);
  } catch {
    console.error(`저장소가 없다: ${ROOT}`);
    process.exit(1);
  }
  for (const ws of workspaces) {
    const sessionsDir = join(ROOT, ws, 'sessions');
    let ids;
    try {
      ids = await fs.readdir(sessionsDir);
    } catch {
      continue;
    }
    for (const id of ids) {
      const dir = join(sessionsDir, id);
      if (sessions.has(dir)) continue;
      sessions.set(dir, { label: `${ws}/${id.slice(0, 8)}`, agent: '', replay: [], turns: [] });
    }
  }
}

async function sample(dir, s) {
  try {
    const { mtimeMs } = await fs.stat(join(dir, 'replay.log'));
    if (s.lastReplay === undefined || mtimeMs > s.lastReplay) {
      s.lastReplay = mtimeMs;
      s.replay.push(mtimeMs);
      journal({ dir, label: s.label, kind: 'replay', at: mtimeMs });
    }
  } catch {
    /* 아직 없음 */
  }

  const start = await readAt(join(dir, 'turn-start.json'));
  if (start && start.at !== s.lastStart) {
    s.lastStart = start.at;
    s.agent ||= start.agent;
    if (start.at >= startedAt) {
      s.turns.push({ at: start.at, kind: 'start' });
      journal({ dir, label: s.label, agent: s.agent, kind: 'start', at: start.at });
      console.log(`[${stamp()}] ${s.label} ${s.agent || '?'} — 턴 시작`);
    }
  }

  const end = await readAt(join(dir, 'turn-signal.json'));
  if (end && end.at !== s.lastEnd) {
    s.lastEnd = end.at;
    s.agent ||= end.agent;
    if (end.at < startedAt) return;
    s.turns.push({ at: end.at, kind: 'end' });
    journal({ dir, label: s.label, agent: s.agent, kind: 'end', at: end.at });
    const started = [...s.turns].reverse().find((t) => t.kind === 'start' && t.at <= end.at);
    const len = started ? ((end.at - started.at) / 1000).toFixed(1) : '?';
    console.log(`[${stamp()}] ${s.label} ${s.agent || '?'} — 턴 종료 (${len}초)`);
  }
}

function stamp() {
  return new Date().toTimeString().slice(0, 8);
}

// 턴 구간 [start, end]로 잘린 출력 간격의 최대값. 구간 시작 직전의 마지막 출력을 기준점으로
// 쓰고, 구간 끝(턴 종료)까지의 꼬리 침묵도 하나의 간격으로 센다.
function maxGapInTurn(replay, start, end) {
  const before = replay.filter((t) => t <= start).pop();
  const inside = replay.filter((t) => t > start && t <= end);
  const points = [before ?? start, ...inside, end];
  let max = 0;
  let atIdx = 0;
  for (let i = 1; i < points.length; i++) {
    const gap = points[i] - points[i - 1];
    if (gap > max) {
      max = gap;
      atIdx = i;
    }
  }
  return { max, tail: atIdx === points.length - 1, chunks: inside.length };
}

function report() {
  console.log('\n=== 턴별 최대 무출력 구간 ===\n');
  const rows = [];
  for (const s of sessions.values()) {
    const starts = s.turns.filter((t) => t.kind === 'start');
    for (const st of starts) {
      const end = s.turns.find((t) => t.kind === 'end' && t.at > st.at);
      const endAt = end ? end.at : Date.now();
      const { max, tail, chunks } = maxGapInTurn(s.replay, st.at, endAt);
      rows.push({
        label: s.label,
        agent: s.agent || '?',
        len: (endAt - st.at) / 1000,
        max: max / 1000,
        tail,
        chunks,
        open: !end,
      });
    }
  }
  if (!rows.length) {
    console.log('관측된 턴이 없다. 앱에서 세션을 굴리는 동안 돌려야 한다.');
    return;
  }
  console.log('세션                          하니스   턴 길이   최대 공백   출력 수  비고');
  for (const r of rows) {
    const note = [r.open ? '진행 중' : '', r.tail ? '종료 직전 침묵' : ''].filter(Boolean).join(' ');
    console.log(
      `${r.label.padEnd(30)}${r.agent.padEnd(9)}${r.len.toFixed(1).padStart(7)}초${r.max.toFixed(2).padStart(10)}초${String(r.chunks).padStart(8)}  ${note}`,
    );
  }
  const byAgent = new Map();
  for (const r of rows) byAgent.set(r.agent, Math.max(byAgent.get(r.agent) ?? 0, r.max));
  console.log('\n하니스별 최대:');
  for (const [agent, max] of byAgent) console.log(`  ${agent.padEnd(8)} ${max.toFixed(2)}초`);
}

function loadJournal() {
  let raw;
  try {
    raw = readFileSync(JOURNAL, 'utf8');
  } catch {
    console.error(`저널이 없다: ${JOURNAL}`);
    process.exit(1);
  }
  for (const line of raw.split('\n')) {
    if (!line.trim()) continue;
    let rec;
    try {
      rec = JSON.parse(line);
    } catch {
      continue;
    }
    let s = sessions.get(rec.dir);
    if (!s) {
      s = { label: rec.label, agent: '', replay: [], turns: [] };
      sessions.set(rec.dir, s);
    }
    if (rec.agent) s.agent ||= rec.agent;
    if (rec.kind === 'replay') s.replay.push(rec.at);
    else s.turns.push({ at: rec.at, kind: rec.kind });
  }
  for (const s of sessions.values()) s.replay.sort((a, b) => a - b);
}

let stopping = false;
function finish() {
  if (stopping) return;
  stopping = true;
  report();
  process.exit(0);
}
process.on('SIGINT', finish);
if (runFor) setTimeout(finish, runFor * 1000);

if (mode === 'report') {
  loadJournal();
  report();
  process.exit(0);
}

await scan();
console.log(
  `관측 시작 — ${ROOT}\n세션 ${sessions.size}개를 ${POLL_MS}ms로 폴링한다. 앱에서 세션을 굴려라. 끝내려면 Ctrl+C.\n`,
);
setInterval(scan, RESCAN_MS);
setInterval(async () => {
  for (const [dir, s] of sessions) await sample(dir, s);
}, POLL_MS);
