// 격리 서브의 두 관문을 함께 잰다 (0.5.0 4단계, B-8).
//   1. worktree 안에서 전역 훅이 도는가 — 시작·종료 신호 파일이 그 세션 폴더에 떨어지는가
//   2. 우리가 실제로 붙이는 기동 인자 옆에 첫 프롬프트를 세워도 그대로 도는가
// 사용: node scripts/probe-worktree-hook.mjs <claude|codex|agy> <worktree경로> <wsDir> <sessionId> [초]
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
const require = createRequire(new URL('../apps/extension/package.json', import.meta.url));
const pty = require('node-pty');

const [harness, worktree, wsDir, sessionId, secsRaw] = process.argv.slice(2);
const secs = Number(secsRaw) || 60;
const PROMPT = 'Reply with exactly the word ALPHA and nothing else. Do not use any tools.';
const storageRoot = fileURLToPath(new URL('file://' + process.env.HOME + '/agentbridge/'));
const runPrefix = `${process.execPath} ${join(storageRoot, 'bin', 'agentbridge.js')}`;

// 어댑터가 만드는 것과 같은 인자 + 첫 프롬프트
const ARGS = {
  claude: ['--session-id', sessionId, '--add-dir', wsDir, '--allowedTools', `Bash(${runPrefix} *)`, PROMPT],
  codex: ['-c', `sandbox_workspace_write.writable_roots=${JSON.stringify([storageRoot.replace(/\/$/, '')])}`, PROMPT],
  agy: ['--add-dir', worktree, '--dangerously-skip-permissions', '-i', PROMPT],
};
if (!ARGS[harness]) { console.error('harness: claude|codex|agy'); process.exit(2); }

const env = {
  ...process.env,
  AGENTBRIDGE_WS_DIR: wsDir,
  AGENTBRIDGE_WS_SESSION: sessionId,
};
const p = pty.spawn(harness, ARGS[harness], { name: 'xterm-256color', cols: 100, rows: 32, cwd: worktree, env });
let buf = '';
p.onData((d) => {
  buf += d;
  for (const m of d.matchAll(/\x1b\[\?(\d+)\$p/g)) p.write(`\x1b[?${m[1]};2$y`);
  if (/\x1b\[0?c/.test(d)) p.write('\x1b[?1;2c');
  if (/\x1b\[>0?c/.test(d)) p.write('\x1b[>0;276;0c');
  if (/\x1b\[6n/.test(d)) p.write('\x1b[1;1R');
});
const clean = (s) => s
  .replace(/\x1b\][0-9]+;[^\x07\x1b]*(\x07|\x1b\\)/g, '')
  .replace(/\x1b[PX^_][\s\S]*?\x1b\\/g, '')
  .replace(/\x1b\[[0-9;?=><!$"' ]*[a-zA-Z@`{|}~]/g, '')
  .replace(/\x1b[()][AB012]/g, '').replace(/\x1b[=>ME78]/g, '')
  .replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/g, '');

setTimeout(() => {
  const dir = join(wsDir, 'sessions', sessionId);
  const read = (name) => {
    const f = join(dir, name);
    if (!existsSync(f)) return null;
    try { return JSON.parse(readFileSync(f, 'utf8')); } catch { return 'unparsable'; }
  };
  const start = read('turn-start.json');
  const signal = read('turn-signal.json');
  const captured = read('captured.json');
  const screen = clean(buf);
  console.log(`===== ${harness} =====`);
  console.log(`bytes=${buf.length}`);
  console.log(`ALPHA on screen = ${/ALPHA/.test(screen)}`);
  console.log(`turn-start  = ${start ? `있음 (${start.event})` : '없음'}`);
  console.log(`turn-signal = ${signal ? `있음 (${signal.event}, complete=${signal.complete})` : '없음'}`);
  console.log(`captured    = ${captured ? '있음' : '없음(claude는 정상)'}`);
  console.log(`trust prompt 흔적 = ${/[Tt]rust|신뢰|Do you trust/.test(screen)}`);
  console.log('-- 화면 꼬리 --');
  console.log(screen.split('\n').map((l) => l.replace(/\s+$/, '')).filter(Boolean).slice(-12).join('\n'));
  try { p.kill(); } catch {}
  process.exit(0);
}, secs * 1000);
