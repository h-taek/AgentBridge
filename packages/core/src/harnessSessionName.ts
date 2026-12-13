// 하니스 세션 이름 — 하니스가 저장한 이름을 읽고, 하니스의 이름 바꾸기 길로 넣는다 (0.11.0 spec/03).
// 저장소 모양과 요청 형식의 근거는 research/04. 언제 무엇을 부를지는 호스트가 정한다.

import { createConnection } from 'net';
import { createReadStream, promises as fs } from 'fs';
import { createInterface } from 'readline';
import { execFile, spawn } from 'child_process';
import { request } from 'http';
import { homedir } from 'os';
import { join } from 'path';

// ─── claude ──────────────────────────────────────────────────────────────

// 기록 파일은 작업 폴더마다 다른 projects/<폴더> 아래에 있다. 서브는 worktree에서 뜨기도 하므로
// 폴더를 정하지 않고 id로 찾는다.
export async function findClaudeTranscript(sessionId: string, home = homedir()): Promise<string | null> {
  const root = join(home, '.claude', 'projects');
  let dirs: string[];
  try {
    dirs = await fs.readdir(root);
  } catch {
    return null;
  }
  for (const d of dirs) {
    const file = join(root, d, `${sessionId}.jsonl`);
    try {
      await fs.access(file);
      return file;
    } catch {
      /* 다음 폴더 */
    }
  }
  return null;
}

// 기록 전체에서 마지막 custom-title, 없으면 마지막 ai-title. claude는 사용자가 이름을 정한 뒤에도
// ai-title을 다시 덧붙이므로 종류를 가리지 않고 마지막 줄을 집으면 자동 이름으로 돌아간다.
export async function readClaudeSessionName(sessionId: string, home = homedir()): Promise<string | null> {
  const file = await findClaudeTranscript(sessionId, home);
  if (!file) return null;
  let custom: string | null = null;
  let ai: string | null = null;
  const lines = createInterface({ input: createReadStream(file, { encoding: 'utf8' }), crlfDelay: Infinity });
  for await (const line of lines) {
    const isCustom = line.includes('"custom-title"');
    if (!isCustom && !line.includes('"ai-title"')) continue;
    try {
      const rec = JSON.parse(line) as { type?: string; customTitle?: unknown; aiTitle?: unknown };
      if (rec.type === 'custom-title' && typeof rec.customTitle === 'string' && rec.customTitle.trim()) {
        custom = rec.customTitle;
      } else if (rec.type === 'ai-title' && typeof rec.aiTitle === 'string' && rec.aiTitle.trim()) {
        ai = rec.aiTitle;
      }
    } catch {
      /* 쓰는 중인 줄 */
    }
  }
  return custom ?? ai;
}

// 꺼진 세션: 기록 끝에 custom-title 한 줄. 다시 열면 claude가 이 이름을 받아들인다.
// 기록이 없으면 넣을 곳이 없다 — 빈 기록을 만들면 이어 열기가 대화 없는 파일을 집는다.
export async function appendClaudeCustomTitle(
  sessionId: string,
  name: string,
  home = homedir(),
): Promise<boolean> {
  const file = await findClaudeTranscript(sessionId, home);
  if (!file) return false;
  const line = JSON.stringify({ type: 'custom-title', customTitle: name, sessionId });
  const text = await fs.readFile(file, 'utf8');
  await fs.appendFile(file, (text === '' || text.endsWith('\n') ? '' : '\n') + line + '\n', 'utf8');
  return true;
}

interface ClaudeRegistry {
  pid?: number;
  sessionId?: string;
  messagingSocketPath?: string;
}

function isAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

// 켜진 세션: 그 세션의 메시지 소켓에 rename 요청. 소켓은 claude 기능 플래그로 켜지므로 없을 수
// 있다 — 그때는 'no-socket'을 돌려주고 호출자가 기록 파일로 쓴다. 소켓은 응답을 주지 않는다.
export async function renameClaudeViaSocket(
  sessionId: string,
  name: string,
  home = homedir(),
): Promise<'sent' | 'no-socket'> {
  const dir = join(home, '.claude', 'sessions');
  let files: string[];
  try {
    files = await fs.readdir(dir);
  } catch {
    return 'no-socket';
  }
  for (const f of files) {
    if (!/^\d+\.json$/.test(f)) continue;
    let reg: ClaudeRegistry;
    try {
      reg = JSON.parse(await fs.readFile(join(dir, f), 'utf8')) as ClaudeRegistry;
    } catch {
      continue;
    }
    if (reg.sessionId !== sessionId || typeof reg.pid !== 'number' || !reg.messagingSocketPath) continue;
    if (!isAlive(reg.pid)) continue;
    const keyFile = files.find((k) => k.startsWith(`${reg.pid}.`) && k.endsWith('.key'));
    if (!keyFile) continue;
    const token = (await fs.readFile(join(dir, keyFile), 'utf8')).trim();
    await sendSocketFrames(reg.messagingSocketPath, [
      { type: 'auth', token },
      { type: 'control', action: 'rename', name },
    ]);
    return 'sent';
  }
  return 'no-socket';
}

function sendSocketFrames(path: string, frames: object[], timeoutMs = 5_000): Promise<void> {
  return new Promise((resolve, reject) => {
    const sock = createConnection(path);
    const timer = setTimeout(() => {
      sock.destroy();
      reject(new Error('claude 세션 소켓 응답 없음'));
    }, timeoutMs);
    sock.on('error', (err) => {
      clearTimeout(timer);
      reject(err);
    });
    sock.on('connect', () => {
      sock.end(frames.map((f) => JSON.stringify(f) + '\n').join(''), () => {
        clearTimeout(timer);
        resolve();
      });
    });
  });
}

// ─── codex ───────────────────────────────────────────────────────────────

// session_index.jsonl에는 자동 이름과 바꾼 이름이 한 줄씩 쌓이고 마지막 줄이 DB 값과 같다.
export async function readCodexThreadName(threadId: string, home = homedir()): Promise<string | null> {
  let text: string;
  try {
    text = await fs.readFile(join(home, '.codex', 'session_index.jsonl'), 'utf8');
  } catch {
    return null;
  }
  let name: string | null = null;
  for (const line of text.split('\n')) {
    if (!line.includes(threadId)) continue;
    try {
      const rec = JSON.parse(line) as { id?: string; thread_name?: unknown };
      if (rec.id === threadId && typeof rec.thread_name === 'string' && rec.thread_name.trim()) {
        name = rec.thread_name;
      }
    } catch {
      /* 쓰는 중인 줄 */
    }
  }
  return name;
}

// 켜진 세션과 꺼진 세션이 같다: 앱 서버를 잠깐 띄워 thread/name/set을 보내고 닫는다. 앱 서버는
// 이름만 바꿀 때 MCP 서버를 띄우지 않는다(research/04).
export function setCodexThreadName(args: {
  command: string;
  env: NodeJS.ProcessEnv;
  threadId: string;
  name: string;
  timeoutMs?: number;
}): Promise<void> {
  return new Promise((resolve, reject) => {
    const child = spawn(args.command, ['app-server'], { env: args.env, stdio: ['pipe', 'pipe', 'ignore'] });
    let done = false;
    const finish = (err?: Error) => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      child.kill();
      if (err) reject(err);
      else resolve();
    };
    const timer = setTimeout(() => finish(new Error('codex 앱 서버 응답 없음')), args.timeoutMs ?? 15_000);
    const send = (msg: object) => child.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...msg }) + '\n');
    child.on('error', (err) => finish(err));
    child.stdin.on('error', (err) => finish(err));
    child.on('exit', () => finish(new Error('codex 앱 서버가 응답 전에 끝났다')));
    createInterface({ input: child.stdout }).on('line', (line) => {
      let msg: { id?: number; result?: unknown; error?: { message?: string } };
      try {
        msg = JSON.parse(line);
      } catch {
        return;
      }
      if (msg.id === 1) {
        if (msg.error) return finish(new Error(`codex 앱 서버 초기화 실패: ${msg.error.message ?? ''}`));
        send({ method: 'initialized' });
        send({ id: 2, method: 'thread/name/set', params: { threadId: args.threadId, name: args.name } });
      } else if (msg.id === 2) {
        finish(msg.error ? new Error(`codex 이름 바꾸기 실패: ${msg.error.message ?? ''}`) : undefined);
      }
    });
    send({ id: 1, method: 'initialize', params: { clientInfo: { name: 'agentbridge', version: '0' } } });
  });
}

// ─── agy ─────────────────────────────────────────────────────────────────

function agyAnnotationFile(conversationId: string, home: string): string {
  return join(home, '.gemini', 'antigravity-cli', 'annotations', `${conversationId}.pbtxt`);
}

// protobuf 텍스트 형식의 문자열 이스케이프. agy는 한글을 그대로 쓰므로 따옴표·역슬래시·제어
// 문자만 바꾼다.
export function formatAgyTitleLine(title: string): string {
  const body = title
    .replace(/\\/g, '\\\\')
    .replace(/"/g, '\\"')
    .replace(/\n/g, '\\n')
    .replace(/\r/g, '\\r')
    .replace(/\t/g, '\\t');
  return `title:"${body}"`;
}

const SIMPLE_ESCAPES: Record<string, number> = { n: 10, r: 13, t: 9, '\\': 92, '"': 34, "'": 39 };

// title:"…" 한 줄에서 값을 꺼낸다. 8진·16진 이스케이프는 바이트라 UTF-8로 다시 모은다.
export function parseAgyTitle(pbtxt: string): string | null {
  const m = /^title:\s*"((?:[^"\\]|\\.)*)"/m.exec(pbtxt);
  if (!m) return null;
  const src = Buffer.from(m[1], 'utf8');
  const out: number[] = [];
  for (let i = 0; i < src.length; i++) {
    const c = src[i];
    if (c !== 92) {
      out.push(c);
      continue;
    }
    const next = String.fromCharCode(src[i + 1]);
    if (next in SIMPLE_ESCAPES) {
      out.push(SIMPLE_ESCAPES[next]);
      i += 1;
    } else if (/[0-7]/.test(next)) {
      let j = i + 1;
      let digits = '';
      while (j < src.length && digits.length < 3 && /[0-7]/.test(String.fromCharCode(src[j]))) {
        digits += String.fromCharCode(src[j]);
        j++;
      }
      out.push(parseInt(digits, 8));
      i = j - 1;
    } else if (next === 'x') {
      let j = i + 2;
      let digits = '';
      while (j < src.length && digits.length < 2 && /[0-9a-fA-F]/.test(String.fromCharCode(src[j]))) {
        digits += String.fromCharCode(src[j]);
        j++;
      }
      out.push(parseInt(digits, 16));
      i = j - 1;
    } else {
      out.push(src[i + 1]);
      i += 1;
    }
  }
  const title = Buffer.from(out).toString('utf8');
  return title.trim() ? title : null;
}

export async function readAgyConversationTitle(conversationId: string, home = homedir()): Promise<string | null> {
  try {
    return parseAgyTitle(await fs.readFile(agyAnnotationFile(conversationId, home), 'utf8'));
  } catch {
    return null;
  }
}

// 꺼진 세션: annotations 파일의 title 줄만 바꾼다. 요약 DB는 agy가 대화를 다시 열 때 이 파일에서
// 다시 만든다(research/04).
export async function writeAgyTitleFile(conversationId: string, name: string, home = homedir()): Promise<void> {
  const file = agyAnnotationFile(conversationId, home);
  let text = '';
  try {
    text = await fs.readFile(file, 'utf8');
  } catch {
    /* 아직 제목이 없는 대화 */
  }
  const line = formatAgyTitleLine(name);
  const next = /^title:.*$/m.test(text) ? text.replace(/^title:.*$/m, () => line) : text ? `${line}\n${text}` : line;
  await fs.writeFile(file, next, 'utf8');
}

function listListeningPorts(pid: number): Promise<number[]> {
  return new Promise((resolve) => {
    execFile('lsof', ['-nP', '-a', '-p', String(pid), '-iTCP', '-sTCP:LISTEN'], (err, stdout) => {
      if (err && !stdout) return resolve([]);
      const ports: number[] = [];
      for (const line of String(stdout).split('\n').slice(1)) {
        const m = /:(\d+) \(LISTEN\)/.exec(line);
        if (m) ports.push(Number(m[1]));
      }
      resolve(ports);
    });
  });
}

function postJson(port: number, path: string, body: object, headers: Record<string, string>): Promise<number> {
  return new Promise((resolve) => {
    const data = Buffer.from(JSON.stringify(body), 'utf8');
    const req = request(
      {
        host: '127.0.0.1',
        port,
        path,
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'Content-Length': data.length, ...headers },
        timeout: 5_000,
      },
      (res) => {
        res.resume();
        resolve(res.statusCode ?? 0);
      },
    );
    req.on('timeout', () => req.destroy());
    req.on('error', () => resolve(0));
    req.end(data);
  });
}

// 켜진 세션: 그 agy 프로세스가 127.0.0.1에 연 포트 둘 중 평문 HTTP 쪽이 받는다. 어느 쪽인지
// 알려 주는 것이 없어 차례로 보낸다(HTTPS 쪽은 400).
export async function updateAgyTitleViaServer(args: {
  pid: number;
  token: string;
  conversationId: string;
  name: string;
}): Promise<void> {
  const ports = await listListeningPorts(args.pid);
  if (ports.length === 0) throw new Error('agy 언어 서버 포트를 찾지 못했다');
  for (const port of ports) {
    const status = await postJson(
      port,
      '/product.v1.ConversationService/UpdateConversation',
      { conversationId: args.conversationId, annotations: { title: args.name } },
      { 'Connect-Protocol-Version': '1', 'x-antigravity-csrf-token': args.token },
    );
    if (status === 200) return;
  }
  throw new Error('agy 언어 서버가 이름 바꾸기를 받지 않았다');
}
