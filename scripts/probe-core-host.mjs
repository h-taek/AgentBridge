// 가짜 화면으로 core 하나를 끝까지 돌려 본다 — 실제 하니스 세션 하나로 한 턴 → 턴 기록 → 수동 요약 →
// CLI context·turns → 세션 삭제.
// 사용: node scripts/probe-core-host.mjs <core.sock> <core 버전> <워크스페이스 폴더> [하니스] [프롬프트]
//   윈도우에서는 소켓 자리에 core.json의 endpoint를 준다.
//   하니스 자리에 shell을 주면 셸 세션에 명령 하나를 친다. PROBE_SHELL=<셸 경로>로 셸을 고른다.
//   CLI 단계는 PROBE_CLI=<ergane 실행 파일>과 PROBE_HOME=<core를 띄운 HOME>이 있을 때만 돈다.
//   윈도우의 codex는 홈을 바꿔 띄워도 사용자의 실제 ~/.codex를 쓴다. core와 이 스크립트에 같은 CODEX_HOME(PROBE_HOME 아래)을
//   주지 않으면 codex를 띄우지 않고 멈춘다.
//   PROBE_PROMPT_FILE=<파일>이면 그 파일의 글이 프롬프트다(윈도우의 명령줄 한도보다 긴 것).
//   PROBE_NO_REFINE=1이면 요약하지 않는다(가짜 모델로 볼 때).
//   PROBE_RESUME=1이면 한 턴을 더 시켜 도중에 중단하고, 탭을 닫았다가 이어 열어 또 한 턴을 돌린다.
//   PROBE_KEEP=1이면 세션을 지우지 않는다. PROBE_HOLD=<초>면 끝내기 전에 세션을 그만큼 띄워 둔다.
import net from 'node:net';
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { join, relative, isAbsolute } from 'node:path';

const [sock, version, wsPath, harness = 'claude', given = 'Reply with exactly one word: PONG'] =
  process.argv.slice(2);
const prompt = process.env.PROBE_PROMPT_FILE ? readFileSync(process.env.PROBE_PROMPT_FILE, 'utf8') : given;
if (!sock || !version || !wsPath) {
  console.error('사용: node scripts/probe-core-host.mjs <core.sock> <버전> <워크스페이스 폴더> [하니스] [프롬프트]');
  process.exit(2);
}

if (sock.startsWith('\\\\.\\pipe\\') && harness === 'codex') {
  const { CODEX_HOME, PROBE_HOME } = process.env;
  const inside = CODEX_HOME && PROBE_HOME ? relative(PROBE_HOME, CODEX_HOME) : '..';
  if (inside.startsWith('..') || isAbsolute(inside)) {
    console.error('CODEX_HOME이 PROBE_HOME 아래가 아니다. 그대로 띄우면 사용자의 실제 설정과 로그인을 쓴다.');
    process.exit(2);
  }
}

const conn = net.createConnection(sock);
let buf = '';
let nextId = 1;
const waiting = new Map();
const events = [];
let screen = '';
let screenAll = ''; // 확인 창 세기용(잘리지 않음)
let sessionId = null;

conn.on('data', (d) => {
  buf += d.toString('utf8');
  let i;
  while ((i = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, i);
    buf = buf.slice(i + 1);
    if (!line) continue;
    const msg = JSON.parse(line);
    if (msg.id != null && waiting.has(msg.id)) {
      waiting.get(msg.id)(msg);
      waiting.delete(msg.id);
      continue;
    }
    if (msg.method === 'session.output' && msg.params?.sessionId === sessionId) {
      const text = Buffer.from(msg.params.dataBase64, 'base64').toString('utf8');
      screen = (screen + text).slice(-20000);
      screenAll += text;
      answerQueries(text);
      answerTrust();
      continue;
    }
    events.push(msg.method);
  }
});

function call(method, params, timeoutMs = 120000) {
  const id = nextId++;
  conn.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  return new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error(`${method} 시한 초과`)), timeoutMs);
    waiting.set(id, (msg) => {
      clearTimeout(t);
      if (msg.error) reject(new Error(`${method}: ${JSON.stringify(msg.error)}`));
      else resolve(msg.result);
    });
  });
}

// xterm이 하던 터미널 질의 응답(DECRQM·DA1·DA2)을 흉내 낸다.
function answerQueries(text) {
  const replies = [];
  for (const m of text.matchAll(/\x1b\[\?(\d+)\$p/g)) replies.push(`\x1b[?${m[1]};2$y`);
  if (/\x1b\[0?c/.test(text)) replies.push('\x1b[?1;2c');
  if (/\x1b\[>0?c/.test(text)) replies.push('\x1b[>0;276;0c');
  for (const r of replies) {
    call('session.input', { sessionId, dataBase64: Buffer.from(r).toString('base64') }).catch(() => {});
  }
}

// 사람이 하던 폴더 신뢰 확인(claude의 '이 폴더를 신뢰하는가'·'--add-dir 폴더를 더할까')에 '예'로 답한다.
let trustAnswered = 0;
function answerTrust() {
  const tail = plain(screenAll).replace(/\s+/g, '');
  const found = tail.match(/Yes,Itrustthisfolder|Yes,addit|Trustandcontinue|Trustallandcontinue/g) || [];
  // codex는 답한 창을 한 번 더 그린다. 두 번 답하면 번호 키가 지시로 들어간다.
  const asks = harness === 'codex' ? new Set(found).size : found.length;
  if (asks > trustAnswered) {
    trustAnswered = asks;
    // claude는 '아니오'가, codex 훅 검토는 '검토'가 기본 선택이라 한 칸 내리고, codex 폴더 신뢰는 '신뢰'가 기본이라 바로 Enter.
    const last = tail.slice(tail.search(/(Yes,Itrustthisfolder|Yes,addit|Trustandcontinue|Trustallandcontinue)(?!.*(Yes,Itrustthisfolder|Yes,addit|Trustandcontinue|Trustallandcontinue))/));
    // codex 훅 검토는 응용 커서 모드라 화살표 대신 번호 키로 고른다.
    const down = /^Trustandcontinue/.test(last) ? '' : /^Trustallandcontinue/.test(last) ? '2' : '\x1b[B';
    setTimeout(() => {
      if (down) call('session.input', { sessionId, dataBase64: Buffer.from(down).toString('base64') }).catch(() => {});
      setTimeout(() => {
        call('session.input', { sessionId, dataBase64: Buffer.from('\r').toString('base64') }).catch(() => {});
      }, 300);
    }, 500);
  }
}

const plain = (s) => s.replace(/\x1b\[[0-9;?<>=$]*[ -/]*[@-~]/g, '').replace(/\x1b[\]P_^][^\x07\x1b]*(\x07|\x1b\\)/g, '').replace(/\x1b./g, '');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const step = (name, detail = '') => console.log(`--- ${name}${detail ? ` ${detail}` : ''}`);

async function main() {
  await new Promise((r) => conn.once('connect', r));
  const hello = await call('hello', { client: 'host', app: 'desktop', version, protocol: 1 });
  step('hello', `core ${hello.coreVersion}`);

  const { workspaces } = await call('host.workspaces.set', { workspaces: [wsPath] });
  const ws = workspaces[0].workspaceId;
  step('workspace', ws);

  const isShell = harness === 'shell';
  const what = isShell ? { kind: 'shell', shell: process.env.PROBE_SHELL } : { kind: 'cli', harness, prompt };
  const created = await call('session.create', { workspacePath: wsPath, ...what, cols: 120, rows: 32 });
  sessionId = created.sessionId;
  step('session.create', sessionId);
  if (isShell) return shellSession();

  const t0 = Date.now();
  let turn = null;
  while (Date.now() - t0 < 180000) {
    await sleep(2000);
    const ctx = await call('context.get', { workspaceId: ws });
    turn = ctx.turns.find((t) => t.sessionId === sessionId);
    if (turn) break;
  }
  if (!turn) {
    step('턴 기록 없음 — 화면 끝부분');
    console.log(plain(screen).slice(-3000));
    process.exitCode = 1;
    return finish();
  }
  step('턴 기록', `${Math.round((Date.now() - t0) / 1000)}초 — user=${JSON.stringify(turn.user.slice(0, 60))} answer=${JSON.stringify((turn.assistantBody || '').slice(0, 60))}`);

  if (!process.env.PROBE_NO_REFINE) {
    const refined = await call('context.refine', { workspaceId: ws }, 180000);
    step('context.refine', JSON.stringify(refined));
  }

  if (process.env.PROBE_CLI && process.env.PROBE_HOME) {
    const home = process.env.PROBE_HOME;
    const roots = ['ergane/dev', 'ergane'].map((root) => join(home, root, 'workspaces', ws));
    const env = {
      ...process.env,
      HOME: home,
      USERPROFILE: home,
      ERGANE_WS_DIR: roots.find((dir) => existsSync(dir)),
      ERGANE_WS_SESSION: sessionId,
    };
    for (const args of [['context'], ['turns', '--last', '2']]) {
      step(`CLI ${args.join(' ')}`);
      console.log(execFileSync(process.env.PROBE_CLI, args, { env, encoding: 'utf8' }).slice(0, 1500));
    }
  }

  if (process.env.PROBE_RESUME) await interruptAndResume(ws);

  return leave();
}

const type = (text) => call('session.input', { sessionId, dataBase64: Buffer.from(text).toString('base64') });

/** 화면에 치고 보낸다. 여러 글자가 한꺼번에 오면 붙여넣기로 보는 하니스가 있어 Enter를 따로 친다. */
async function ask(text) {
  await type(text);
  await sleep(800);
  await type('\r');
}

/** 도는 턴을 중단하고, 탭을 닫았다가 같은 대화를 이어 열어 한 턴을 돌린다. 답이 나오기 전에 끊긴 턴은 기록되지 않는다. */
async function interruptAndResume(ws) {
  const turns = async () => (await call('context.get', { workspaceId: ws })).turns.filter((t) => t.sessionId === sessionId);
  await sleep(2000);
  await ask('SLOWTEST 1부터 500까지 한 줄에 하나씩 세어라');
  await sleep(6000);
  // opencode는 Esc를 두 번 받아야 멈춘다.
  for (const key of { hermes: ['\x03'], opencode: ['\x1b', '\x1b'] }[harness] ?? ['\x1b']) {
    await type(key);
    await sleep(400);
  }
  step('중단');
  await sleep(8000);
  await call('session.detach', { sessionId });
  await sleep(1500);
  screen = '';
  await call('session.open', { sessionId, cols: 120, rows: 32 });
  // 앞 대화가 그려지면 곧 글을 받을 준비가 된다. 새 홈의 hermes는 그 전에 사용 정보를 보낼지 한 번 묻는다. 기본값(보내지 않음)으로 답한다.
  let declined = false;
  for (const end = Date.now() + 200000; Date.now() < end && !plain(screen).includes('SLOWTEST'); await sleep(500)) {
    if (declined || !/Help improve Hermes\?[\s\S]*default 2/.test(plain(screen))) continue;
    declined = true;
    await type('\r');
  }
  await sleep(6000);
  const again = '다시 한 단어로 답하라: PONG';
  await ask(again);
  let found = false;
  for (const end = Date.now() + 60000; Date.now() < end && !found; await sleep(500)) found = (await turns()).some((t) => t.user.includes(again));
  for (const t of await turns()) step('턴', `user=${JSON.stringify(t.user.slice(0, 40))} answer=${JSON.stringify((t.assistantBody || '').slice(0, 40))}`);
  if (found) return;
  step('이어 연 뒤의 턴이 기록되지 않았다');
  console.log(plain(screen).slice(-1500));
  process.exitCode = 1;
}

/** 명령 하나를 치고 그 결과가 화면에 나오는지 본다. */
async function shellSession() {
  await sleep(3000);
  await type('echo "PO""NG 한글"\r');
  const until = Date.now() + 15000;
  while (Date.now() < until && !/PO"*NG 한글/.test(plain(screen).replace('echo "PO""NG 한글"', ''))) await sleep(200);
  step('셸 화면');
  console.log(plain(screen).slice(-800));
  return leave();
}

async function leave() {
  if (process.env.PROBE_HOLD) {
    step('붙든 채 기다림', `${process.env.PROBE_HOLD}초`);
    await sleep(Number(process.env.PROBE_HOLD) * 1000);
  }
  await call('session.detach', { sessionId });
  step('session.detach');
  await sleep(1500);
  if (!process.env.PROBE_KEEP) {
    await call('session.delete', { sessionId }, 120000);
    step('session.delete');
  }
  return finish();
}

function finish() {
  step('받은 이벤트', [...new Set(events)].join(', '));
  conn.end();
}

main().catch((e) => {
  console.error(e.message);
  console.log(plain(screen).slice(-2000));
  process.exitCode = 1;
  conn.end();
});
