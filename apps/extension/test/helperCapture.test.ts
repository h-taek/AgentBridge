import { strict as assert } from 'assert';
import { promises as fs } from 'fs';
import { existsSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import { spawn } from 'child_process';

// 번들된 헬퍼(에스빌드 self-contained CJS). 실제 배치(<루트>/bin/)를 흉내내 복사해서 돌린다 —
// 헬퍼가 자기 위치에서 저장소 루트를 계산하기 때문이다(0.5.0 A-3).
const BUNDLED_HELPER = join(__dirname, '..', 'resources', 'bin', 'agentbridge-memory.js');
let HELPER = BUNDLED_HELPER;

function runHelper(args: string[], stdin: string, extraEnv: Record<string, string>): Promise<string> {
  return new Promise((resolve) => {
    const p = spawn('node', [HELPER, ...args], { env: { ...process.env, ...extraEnv } });
    let out = '';
    p.stdout.on('data', (c) => {
      out += String(c);
    });
    p.stderr.on('data', () => {});
    p.stdin.write(stdin);
    p.stdin.end();
    p.on('close', () => resolve(out));
  });
}

describe('agentbridge-memory — sessions/<token>/captured.json', () => {
  let userData: string;
  const WS = 'ws-1111';
  const TOKEN = 'sess-aaaa';
  const baseArgs = (event: string, agent: string): string[] => [
    'inject', '--agent', agent, '--event', event,
  ];
  const wsEnv = (): Record<string, string> => ({
    AGENTBRIDGE_WS_DIR: join(userData, 'workspaces', WS),
  });

  beforeEach(async () => {
    userData = await fs.mkdtemp(join(tmpdir(), 'agentbridge-helpercap-'));
    // 세션 디렉토리를 미리 생성 (헬퍼는 mkdir하지 않고 그대로 쓴다).
    await fs.mkdir(join(userData, 'workspaces', WS, 'sessions', TOKEN), { recursive: true });
    await fs.mkdir(join(userData, 'bin'), { recursive: true });
    HELPER = join(userData, 'bin', 'agentbridge-memory.js');
    await fs.copyFile(BUNDLED_HELPER, HELPER);
  });
  afterEach(async () => {
    await fs.rm(userData, { recursive: true, force: true });
  });

  it('codex: stdin session_id를 sessions/<token>/captured.json에 쓴다', async () => {
    await runHelper(
      baseArgs('UserPromptSubmit', 'codex'),
      JSON.stringify({ session_id: '019e-codex', prompt: 'hi' }),
      { AGENTBRIDGE_WS_SESSION: TOKEN, ...wsEnv() },
    );
    const capturedPath = join(userData, 'workspaces', WS, 'sessions', TOKEN, 'captured.json');
    const raw = await fs.readFile(capturedPath, 'utf8');
    const obj = JSON.parse(raw);
    assert.equal(obj.modelSessionId, '019e-codex');
    assert.equal(obj.agent, 'codex');
  });

  it('토큰 env가 없으면 캡처 파일을 만들지 않는다', async () => {
    await runHelper(
      baseArgs('UserPromptSubmit', 'codex'),
      JSON.stringify({ session_id: 'x', prompt: 'hi' }),
      {},
    );
    const capturedPath = join(userData, 'workspaces', WS, 'sessions', TOKEN, 'captured.json');
    assert.equal(existsSync(capturedPath), false);
  });

  it('claude는 캡처 대상이 아니다', async () => {
    await runHelper(
      baseArgs('UserPromptSubmit', 'claude'),
      JSON.stringify({ session_id: 'x', prompt: 'hi' }),
      { AGENTBRIDGE_WS_SESSION: TOKEN, ...wsEnv() },
    );
    const capturedPath = join(userData, 'workspaces', WS, 'sessions', TOKEN, 'captured.json');
    assert.equal(existsSync(capturedPath), false);
  });
});

// 승인 대기 신호 — PermissionRequest 훅. 승인 결정도 맥락 주입도 아니므로 어느 출구에서든
// 표준 출력이 비고 0으로 끝나야 한다(claude는 이 이벤트의 exit 2를 거절로 읽는다).
describe('agentbridge-memory — PermissionRequest (permission-wait.json)', () => {
  let userData: string;
  const WS = 'ws-2222';
  const TOKEN = 'sess-bbbb';
  let helper: string;
  let sessionDir: string;

  function run(
    agent: string,
    env: Record<string, string | undefined>,
  ): Promise<{ code: number | null; stdout: string }> {
    return new Promise((resolve) => {
      const merged: NodeJS.ProcessEnv = { ...process.env, ...env };
      for (const k of Object.keys(env)) if (env[k] === undefined) delete merged[k];
      const p = spawn('node', [helper, 'inject', '--agent', agent, '--event', 'PermissionRequest'], {
        env: merged,
      });
      let stdout = '';
      p.stdout.on('data', (c) => {
        stdout += String(c);
      });
      p.stderr.on('data', () => {});
      p.stdin.on('error', () => {}); // 헬퍼가 stdin을 읽지 않고 끝나도 된다
      p.stdin.end(JSON.stringify({ session_id: 'x', tool_name: 'Bash' }));
      p.on('close', (code) => resolve({ code, stdout }));
    });
  }

  beforeEach(async () => {
    userData = await fs.mkdtemp(join(tmpdir(), 'agentbridge-helperperm-'));
    sessionDir = join(userData, 'workspaces', WS, 'sessions', TOKEN);
    await fs.mkdir(sessionDir, { recursive: true });
    await fs.mkdir(join(userData, 'bin'), { recursive: true });
    helper = join(userData, 'bin', 'agentbridge-memory.js');
    await fs.copyFile(BUNDLED_HELPER, helper);
  });
  afterEach(async () => {
    await fs.rm(userData, { recursive: true, force: true });
  });

  for (const agent of ['claude', 'codex']) {
    it(`${agent}: 세션 폴더에 permission-wait.json을 쓰고, 아무것도 출력하지 않고, 0으로 끝난다`, async () => {
      const before = Date.now();
      const r = await run(agent, {
        AGENTBRIDGE_WS_DIR: join(userData, 'workspaces', WS),
        AGENTBRIDGE_WS_SESSION: TOKEN,
      });
      assert.equal(r.code, 0);
      assert.equal(r.stdout, '');
      const obj = JSON.parse(await fs.readFile(join(sessionDir, 'permission-wait.json'), 'utf8'));
      assert.equal(obj.agent, agent);
      assert.equal(obj.event, 'PermissionRequest');
      assert.ok(obj.at >= before);
      // 승인 대기만 쓴다 — 세션 id 캡처·턴 신호는 건드리지 않는다.
      assert.equal(existsSync(join(sessionDir, 'captured.json')), false);
      assert.equal(existsSync(join(sessionDir, 'turn-start.json')), false);
    });
  }

  it('AGENTBRIDGE_WS_DIR가 없으면 아무것도 쓰지 않고, 아무것도 출력하지 않고, 0으로 끝난다', async () => {
    const r = await run('claude', {
      AGENTBRIDGE_WS_DIR: undefined,
      AGENTBRIDGE_WS_SESSION: TOKEN,
    });
    assert.equal(r.code, 0);
    assert.equal(r.stdout, '');
    assert.equal(existsSync(join(sessionDir, 'permission-wait.json')), false);
  });

  it('세션 토큰이 없거나 저장소 루트 밖이면 쓰지 않고 조용히 0으로 끝난다', async () => {
    const noToken = await run('codex', {
      AGENTBRIDGE_WS_DIR: join(userData, 'workspaces', WS),
      AGENTBRIDGE_WS_SESSION: undefined,
    });
    assert.deepEqual([noToken.code, noToken.stdout], [0, '']);
    const outside = await fs.mkdtemp(join(tmpdir(), 'agentbridge-outside-'));
    try {
      const out = await run('claude', { AGENTBRIDGE_WS_DIR: outside, AGENTBRIDGE_WS_SESSION: TOKEN });
      assert.deepEqual([out.code, out.stdout], [0, '']);
      assert.equal(existsSync(join(outside, 'sessions', TOKEN, 'permission-wait.json')), false);
    } finally {
      await fs.rm(outside, { recursive: true, force: true });
    }
    assert.equal(existsSync(join(sessionDir, 'permission-wait.json')), false);
  });

  // main()이 예외로 끝나는 출구(main().catch의 대체 출력). 승인 대기 이벤트는 여기서도 표준 출력이 비어야
  // 하고, 같은 조건의 다른 이벤트는 안전한 빈 맥락을 낸다는 점을 대조로 함께 본다.
  // 예외는 헬퍼 코드가 부른 path.dirname에서만 터뜨려 만든다 — 노드 로더의 호출은 건드리지 않는다.
  describe('main().catch 출구', () => {
    async function runWithBoom(event: string): Promise<{ code: number | null; stdout: string; stderr: string }> {
      const preload = join(userData, 'boom.js');
      await fs.writeFile(
        preload,
        "const path = require('path');\n" +
          'const orig = path.dirname;\n' +
          'path.dirname = function (p) {\n' +
          "  if (new Error().stack.includes('agentbridge-memory.js')) throw new Error('boom');\n" +
          '  return orig.call(this, p);\n' +
          '};\n',
      );
      return new Promise((resolve) => {
        const p = spawn('node', ['-r', preload, helper, 'inject', '--agent', 'claude', '--event', event], {
          env: {
            ...process.env,
            AGENTBRIDGE_WS_DIR: join(userData, 'workspaces', WS),
            AGENTBRIDGE_WS_SESSION: TOKEN,
          },
        });
        let stdout = '';
        let stderr = '';
        p.stdout.on('data', (c) => {
          stdout += String(c);
        });
        p.stderr.on('data', (c) => {
          stderr += String(c);
        });
        p.stdin.on('error', () => {});
        p.stdin.end('{}');
        p.on('close', (code) => resolve({ code, stdout, stderr }));
      });
    }

    it('PermissionRequest는 예외로 끝나도 표준 출력이 비고 0으로 끝난다', async () => {
      const r = await runWithBoom('PermissionRequest');
      assert.match(r.stderr, /boom/); // main().catch를 실제로 탔다
      assert.deepEqual([r.code, r.stdout], [0, '']);
      assert.equal(existsSync(join(sessionDir, 'permission-wait.json')), false);
    });

    it('대조 — 같은 예외에서 UserPromptSubmit은 빈 맥락 JSON을 낸다', async () => {
      const r = await runWithBoom('UserPromptSubmit');
      assert.match(r.stderr, /boom/);
      assert.equal(r.code, 0);
      assert.notEqual(r.stdout, '');
      assert.doesNotThrow(() => JSON.parse(r.stdout));
    });
  });
});
