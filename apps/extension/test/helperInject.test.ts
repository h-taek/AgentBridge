import { strict as assert } from 'assert';
import { execFileSync } from 'child_process';
import { promises as fsp, realpathSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';

// 훅 주입 (0.11.0 spec/02 §4).
//
// 지시는 띄울 때 실행 인자로 들어간다. 훅은 글을 싣지 않는다. SessionStart는 등록하지 않지만
// 업그레이드 전에 심긴 등록이 남아 있을 수 있다.

// 헬퍼는 <저장소 루트>/bin/에 산다. 자기 위치에서 루트를 계산하므로 배치를 실제와 맞춘다.
// 실제 번들 스크립트로 self-contained 헬퍼를 만든다(번들 정합성까지 검증). ts-node(CommonJS)는
// .mjs를 못 부르므로 자식 프로세스로 돌린다. 테스트 cwd = apps/extension → ../../ = 저장소 루트.
function bundleHelperInto(userData: string): string {
  const bundlePath = join(userData, 'bin', 'agentbridge-memory.js');
  const bundlerScript = join(process.cwd(), '..', '..', 'scripts', 'bundle-helper.mjs');
  execFileSync('node', [bundlerScript, bundlePath], { encoding: 'utf8' });
  return bundlePath;
}

describe('helper inject — 글을 싣지 않는다 (0.11.0 spec/02 §4)', () => {
  let tmp: string;
  let bundlePath: string;
  let wsDir: string;

  before(async function () {
    this.timeout(30000); // esbuild 번들 빌드 여유
    // 헬퍼는 저장소 루트를 실경로로 계산한다(macOS /var → /private/var). 경로 비교를 맞추려고 실경로로 잡는다.
    tmp = realpathSync(await fsp.mkdtemp(join(tmpdir(), 'ab-helper-start-')));
    const userData = join(tmp, 'userdata');
    await fsp.mkdir(join(userData, 'bin'), { recursive: true });
    bundlePath = bundleHelperInto(userData);
    wsDir = join(userData, 'workspaces', 'ws-1');
    await fsp.mkdir(wsDir, { recursive: true });
  });

  after(async () => {
    if (tmp) await fsp.rm(tmp, { recursive: true, force: true });
  });

  function fire(payload: Record<string, unknown>, opts: { agent?: string; event: string; session: string }): any {
    const env: NodeJS.ProcessEnv = { ...process.env, AGENTBRIDGE_WS_DIR: wsDir, AGENTBRIDGE_WS_SESSION: opts.session };
    const out = execFileSync('node', [bundlePath, 'inject', '--agent', opts.agent ?? 'claude', '--event', opts.event], {
      input: JSON.stringify(payload),
      encoding: 'utf8',
      env,
    });
    return JSON.parse(out);
  }

  it('남은 옛 SessionStart 등록에 불려도 글 없이 끝나고, 세션 id 캡처도 턴 시작 신호도 쓰지 않는다', async () => {
    const claude = fire({ source: 'compact', session_id: 's' }, { event: 'SessionStart', session: 'main-1' });
    assert.equal(claude.hookSpecificOutput.additionalContext, '');
    assert.deepEqual(fire({ conversationId: 'c1' }, { agent: 'agy', event: 'SessionStart', session: 'main-1' }), {});
    fire({ source: 'startup', session_id: 'codex-native' }, { agent: 'codex', event: 'SessionStart', session: 'tok-start' });
    const dir = join(wsDir, 'sessions', 'tok-start');
    await assert.rejects(() => fsp.stat(join(dir, 'captured.json')));
    await assert.rejects(() => fsp.stat(join(dir, 'turn-start.json')));
  });

  it('매 턴 훅은 글을 싣지 않는다', () => {
    const turn = fire({ prompt: 'hi' }, { event: 'UserPromptSubmit', session: 'main-1' });
    assert.equal(turn.hookSpecificOutput.additionalContext, '');
    assert.deepEqual(fire({ conversationId: 'c', invocationNum: 0 }, { agent: 'agy', event: 'PreInvocation', session: 'main-1' }), {});
  });

  // 회귀 방지: esbuild가 주석을 제거해 `@agentbridge-helper-version` 마커가 사라지면
  // hookInstaller 버전비교가 번들을 0.0.0으로 읽어 기존 설치본을 영영 갱신하지 않는다(주입 미동작).
  it('번들 출력에 헬퍼 버전 마커가 남아 install 버전비교가 동작한다', async () => {
    const src = await fsp.readFile(bundlePath, 'utf8');
    assert.match(src, /@agentbridge-helper-version \d+\.\d+\.\d+/);
  });
});

describe('helper inject — 턴 시작 신호(0.5.0 W1)', () => {
  let tmp: string;
  let bundlePath: string;
  let userData: string;

  before(async function () {
    this.timeout(30000); // esbuild 번들 빌드 여유
    tmp = await fsp.mkdtemp(join(tmpdir(), 'ab-turnstart-'));
    userData = join(tmp, 'userdata');
    await fsp.mkdir(join(userData, 'bin'), { recursive: true });
    bundlePath = join(userData, 'bin', 'agentbridge-memory.js');
    const bundlerScript = join(process.cwd(), '..', '..', 'scripts', 'bundle-helper.mjs');
    execFileSync('node', [bundlerScript, bundlePath], { encoding: 'utf8' });
    await fsp.mkdir(join(userData, 'workspaces', 'ws-1'), { recursive: true });
    await fsp.mkdir(join(userData, 'workspaces', 'ws-notoken'), { recursive: true });
  });

  after(async () => {
    if (tmp) await fsp.rm(tmp, { recursive: true, force: true });
  });

  function run(agent: string, event: string, stdin: string, token?: string, ws = 'ws-1'): void {
    execFileSync('node', [bundlePath, 'inject', '--agent', agent, '--event', event], {
      input: stdin,
      encoding: 'utf8',
      env: {
        ...process.env,
        AGENTBRIDGE_WS_DIR: join(userData, 'workspaces', ws),
        ...(token ? { AGENTBRIDGE_WS_SESSION: token } : {}),
      },
    });
  }

  async function readTurnStart(token: string, ws = 'ws-1'): Promise<any> {
    const raw = await fsp.readFile(
      join(userData, 'workspaces', ws, 'sessions', token, 'turn-start.json'),
      'utf8',
    );
    return JSON.parse(raw);
  }

  it('codex UserPromptSubmit — turn-start.json을 쓴다', async () => {
    const token = 'sess-codex-start';
    run('codex', 'UserPromptSubmit', JSON.stringify({ prompt: 'hi', session_id: 's-codex' }), token);
    const s = await readTurnStart(token);
    assert.equal(s.agent, 'codex');
    assert.equal(s.event, 'UserPromptSubmit');
    assert.equal(s.sessionId, 's-codex');
    assert.equal(typeof s.at, 'number');
  });

  it('agy PreInvocation — turn-start.json을 쓴다', async () => {
    const token = 'sess-agy-start';
    run('agy', 'PreInvocation', JSON.stringify({ conversationId: 'c-agy' }), token);
    const s = await readTurnStart(token);
    assert.equal(s.agent, 'agy');
    assert.equal(s.event, 'PreInvocation');
    assert.equal(s.sessionId, 'c-agy');
    assert.equal(typeof s.at, 'number');
  });

  it('토큰 env가 없으면 무동작 — 세션 폴더 자체가 안 생긴다', async () => {
    run('claude', 'UserPromptSubmit', JSON.stringify({ prompt: 'hi' }), undefined, 'ws-notoken');
    const sessionsDir = join(userData, 'workspaces', 'ws-notoken', 'sessions');
    await assert.rejects(() => fsp.stat(sessionsDir));
  });
});
