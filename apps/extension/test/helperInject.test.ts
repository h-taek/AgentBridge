import { strict as assert } from 'assert';
import { execFileSync } from 'child_process';
import { promises as fsp, realpathSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import {
  writeProfileDocs,
  resolveProjectProfileId,
  getGlobalDir,
  profileDir,
  profileIndexPath,
} from '@agentbridge/core';

// 훅 주입 (0.11.0 spec/01).
//
// 세션 시작 훅이 안내문을 한 번 싣고, 기억은 목차(index.md)의 자리만 알린다. 매 턴 훅은 다섯 턴마다
// 기록을 돌아보라는 한 블록만 싣는다. 본문은 밀지 않는다 — `memory read` 몫이다.

// 헬퍼는 <저장소 루트>/bin/에 산다. 자기 위치에서 루트를 계산하므로 배치를 실제와 맞춘다.
// 실제 번들 스크립트로 self-contained 헬퍼를 만든다(번들 정합성까지 검증). ts-node(CommonJS)는
// .mjs를 못 부르므로 자식 프로세스로 돌린다. 테스트 cwd = apps/extension → ../../ = 저장소 루트.
function bundleHelperInto(userData: string): string {
  const bundlePath = join(userData, 'bin', 'agentbridge-memory.js');
  const bundlerScript = join(process.cwd(), '..', '..', 'scripts', 'bundle-helper.mjs');
  execFileSync('node', [bundlerScript, bundlePath], { encoding: 'utf8' });
  return bundlePath;
}

describe('helper inject — 세션 시작 안내문 (0.11.0 spec/01 §2·§4)', () => {
  let tmp: string;
  let bundlePath: string;
  let userData: string;
  let globalDir: string;
  let wsDir: string;
  let projDir: string;
  let projectProfileId: string;

  before(async function () {
    this.timeout(30000); // esbuild 번들 빌드 여유
    // 헬퍼는 저장소 루트를 실경로로 계산한다(macOS /var → /private/var). 경로 비교를 맞추려고 실경로로 잡는다.
    tmp = realpathSync(await fsp.mkdtemp(join(tmpdir(), 'ab-helper-start-')));
    userData = join(tmp, 'userdata');
    await fsp.mkdir(join(userData, 'bin'), { recursive: true });
    bundlePath = bundleHelperInto(userData);
    globalDir = getGlobalDir(userData);

    await writeProfileDocs(globalDir, 'default', {
      docs: [
        {
          category: 'conventions',
          slug: 'deploy-flow',
          title: 'Deployment workflow',
          summary: 'Use the release branch and tag before publishing.',
          body: 'Run the release script then tag.',
        },
        {
          category: 'role',
          slug: 'solo',
          title: 'Solo developer',
          summary: 'One person builds and ships everything.',
          body: 'No team review step.',
        },
      ],
    });
    // 핀 항목 — `## Tags`에 `- pinned`.
    await fsp.mkdir(join(profileDir(globalDir, 'default'), 'docs', 'workflows'), { recursive: true });
    await fsp.writeFile(
      join(profileDir(globalDir, 'default'), 'docs', 'workflows', 'structure-first.md'),
      '# Structure first\n\n## Summary\n\nDo not shrink scope to save effort.\n\n## Tags\n\n- pinned\n\n## Details\n\nwhy\n',
      'utf8',
    );

    wsDir = join(userData, 'workspaces', 'ws-1');
    projDir = join(tmp, 'repo-plain');
    await fsp.mkdir(wsDir, { recursive: true });
    await fsp.mkdir(projDir, { recursive: true });
    await fsp.writeFile(
      join(wsDir, 'workspace.json'),
      JSON.stringify({
        workspacePath: projDir,
        sessions: [
          { sessionId: 'main-1' },
          { sessionId: 'sub-1', parentSessionId: 'main-1', agentName: 'a' },
        ],
      }),
      'utf8',
    );
    projectProfileId = await resolveProjectProfileId(projDir);
  });

  after(async () => {
    if (tmp) await fsp.rm(tmp, { recursive: true, force: true });
  });

  function fire(
    payload: Record<string, unknown>,
    opts: { agent?: string; event?: string; session?: string; cli?: string } = {},
  ): any {
    const env: NodeJS.ProcessEnv = { ...process.env, AGENTBRIDGE_WS_DIR: wsDir };
    delete env.AGENTBRIDGE_WS_SESSION;
    delete env.AGENTBRIDGE_CLI;
    if (opts.session) env.AGENTBRIDGE_WS_SESSION = opts.session;
    if (opts.cli) env.AGENTBRIDGE_CLI = opts.cli;
    const out = execFileSync(
      'node',
      [bundlePath, 'inject', '--agent', opts.agent ?? 'claude', '--event', opts.event ?? 'SessionStart'],
      { input: JSON.stringify(payload), encoding: 'utf8', env },
    );
    return JSON.parse(out);
  }

  function startCtx(opts: { session?: string; cli?: string; source?: string } = {}): string {
    return fire({ source: opts.source ?? 'startup', session_id: 's' }, opts).hookSpecificOutput
      .additionalContext as string;
  }

  it('머리·장기 기억·자체 메모리·서브에이전트·언어를 차례로 싣는다', () => {
    const ctx = startCtx({ session: 'main-1' });
    const order = [
      'AgentBridge keeps the conversations and working state of this project',
      '## Long-term memory',
      "## Your agent's own memory",
      '## Subagents',
      '## Language',
    ].map((s) => ctx.indexOf(s));
    assert.ok(order.every((i) => i >= 0), `절이 빠졌다: ${order}`);
    assert.deepEqual([...order].sort((a, b) => a - b), order, '절 순서가 다르다');
    assert.match(ctx, /Open\nthat skill before you run a command\./);
    assert.match(ctx, /Do not write to the memory feature that the agent program you are running in/);
    assert.match(ctx, /record it only with AgentBridge\n`memory add`/);
    // 매 턴 지시문의 절과 단어 매칭은 없다.
    assert.doesNotMatch(ctx, /Do this turn|When to look|word overlap|## 3\. Commands/);
  });

  it('설치본 창에는 실행 명령을 싣지 않는다 — 스킬에 있다', () => {
    const ctx = startCtx({ session: 'main-1' });
    assert.doesNotMatch(ctx, /agentbridge\.js/);
    assert.doesNotMatch(ctx, /In this window/);
  });

  it('개발 창(dev-bin)이면 이 창의 실행 명령을 싣는다', async () => {
    const devCli = join(userData, 'dev-bin', 'agentbridge.js');
    await fsp.mkdir(join(userData, 'dev-bin'), { recursive: true });
    await fsp.writeFile(devCli, '// dev cli\n', 'utf8');
    const ctx = startCtx({ session: 'main-1', cli: devCli });
    assert.match(ctx, /In this window, run every command as below, not with the path in the skill:/);
    assert.ok(ctx.includes(devCli), '개발 CLI 경로가 박혀야 한다');
    // 공용 bin 경로를 AGENTBRIDGE_CLI로 넘기면 스킬과 같으니 싣지 않는다.
    assert.doesNotMatch(startCtx({ session: 'main-1', cli: join(userData, 'bin', 'agentbridge.js') }), /In this window/);
  });

  it('사용자 목차 경로를 싣고, 목차는 핀 절이 먼저·분류 절이 뒤다', async () => {
    const ctx = startCtx({ session: 'main-1' });
    const userIndex = profileIndexPath(globalDir, 'default', 'user');
    assert.ok(ctx.includes(`- User memory index: ${userIndex}`));
    assert.match(ctx, /2\. For each entry under `Pinned`, run `memory read <id>`\./);
    const index = await fsp.readFile(userIndex, 'utf8');
    assert.equal(
      index,
      [
        '# Memory index — user',
        '',
        "Read an entry's body with `memory read <id>`.",
        '',
        '## Pinned',
        '',
        '- workflows/structure-first — Structure first: Do not shrink scope to save effort.',
        '',
        '## Role',
        '',
        '- role/solo — Solo developer: One person builds and ships everything.',
        '',
        '## Conventions',
        '',
        '- conventions/deploy-flow — Deployment workflow: Use the release branch and tag before publishing.',
        '',
      ].join('\n'),
    );
    // 본문은 목차에 없다.
    assert.doesNotMatch(index, /Run the release script/);
  });

  it('프로젝트 기억 폴더가 없으면 프로젝트 줄도 폴더도 만들지 않는다', async () => {
    const ctx = startCtx({ session: 'main-1' });
    assert.doesNotMatch(ctx, /This project's memory index/);
    await assert.rejects(() => fsp.stat(profileDir(globalDir, projectProfileId, 'project')));
  });

  it('프로젝트 기억 폴더가 있으면 프로젝트 목차를 싣는다 — 기억이 없으면 (no entries yet)', async () => {
    const dir = profileDir(globalDir, projectProfileId, 'project');
    await fsp.mkdir(dir, { recursive: true });
    try {
      const ctx = startCtx({ session: 'main-1' });
      const projectIndex = profileIndexPath(globalDir, projectProfileId, 'project');
      assert.ok(ctx.includes(`- This project's memory index: ${projectIndex}`));
      assert.match(await fsp.readFile(projectIndex, 'utf8'), /# Memory index — project\n\n.*\n\n\(no entries yet\)\n/);
    } finally {
      await fsp.rm(dir, { recursive: true, force: true });
    }
  });

  it('목차 내용이 같으면 다시 쓰지 않고, 기억이 바뀌면 다시 만든다', async () => {
    const userIndex = profileIndexPath(globalDir, 'default', 'user');
    startCtx();
    const before = (await fsp.stat(userIndex)).mtimeMs;
    await new Promise((r) => setTimeout(r, 30));
    startCtx();
    assert.equal((await fsp.stat(userIndex)).mtimeMs, before);

    await writeProfileDocs(globalDir, 'default', {
      docs: [{
        category: 'infra',
        slug: 'mac-mini',
        title: 'Mac mini server',
        summary: 'Runs the portfolio stack.',
        body: 'x',
      }],
    });
    startCtx();
    assert.match(await fsp.readFile(userIndex, 'utf8'), /## Infra\n\n- infra\/mac-mini — Mac mini server: Runs the portfolio stack\./);
  });

  it('불린 사유와 상관없이 싣는다 — 압축·이어 하기에도 같다', () => {
    const startup = startCtx({ session: 'main-1' });
    assert.equal(startCtx({ session: 'main-1', source: 'compact' }), startup);
    assert.equal(startCtx({ session: 'main-1', source: 'resume' }), startup);
  });

  it('세션 시작에는 세션 id 캡처도 턴 시작 신호도 쓰지 않는다', async () => {
    fire({ source: 'startup', session_id: 'codex-native' }, { agent: 'codex', session: 'tok-start' });
    const dir = join(wsDir, 'sessions', 'tok-start');
    await assert.rejects(() => fsp.stat(join(dir, 'captured.json')));
    await assert.rejects(() => fsp.stat(join(dir, 'turn-start.json')));
  });

  it('주 세션은 agent start를 쓰라는 문구와 읽기 보고, 서브 세션은 띄우지 말라는 문구다', () => {
    const main = startCtx({ session: 'main-1' });
    assert.match(main, /When the user asks you to start a subagent, start another agent session with\n`agent start`\./);
    assert.match(main, /in the `Subagents` section of the `agentbridge-cli` skill\./);
    assert.doesNotMatch(main, /agentbridge-orchestration/);
    assert.doesNotMatch(main, /This session is a subagent/);

    const sub = startCtx({ session: 'sub-1' });
    assert.match(sub, /This session is a subagent that another agent session \(the main session\)\nstarted\./);
    assert.doesNotMatch(sub, /When the user asks you to start a subagent/);

    // 읽었다는 보고는 주 세션만 한다.
    assert.match(main, /`Pinned memory read: <id>, <id>`/);
    assert.match(main, /`Memory read: <id>, <id>`/);
    assert.match(sub, /2\. For each entry under `Pinned`, run `memory read <id>`\./);
    assert.doesNotMatch(sub, /Pinned memory read:|Memory read:/);

    // 기록에 없는 세션·토큰 없음은 주 세션 문구다.
    assert.match(startCtx({ session: 'nobody' }), /When the user asks you to start a subagent/);
    assert.match(startCtx(), /When the user asks you to start a subagent/);
  });

  it('agy는 injectSteps로 싣는다', () => {
    const res = fire({ conversationId: 'c1' }, { agent: 'agy', session: 'main-1' });
    assert.equal(res.injectSteps.length, 1);
    assert.match(res.injectSteps[0].ephemeralMessage, /## Long-term memory/);
  });

  it('가장 빡빡한 한도(codex 10,000바이트) 아래 9,000바이트 안이다', () => {
    const devCli = join(userData, 'dev-bin', 'agentbridge.js');
    for (const session of ['main-1', 'sub-1']) {
      const bytes = Buffer.byteLength(startCtx({ session, cli: devCli }), 'utf8');
      assert.ok(bytes < 9000, `${session} 안내문이 너무 크다: ${bytes}`);
    }
  });

  // 회귀 방지: esbuild가 주석을 제거해 `@agentbridge-helper-version` 마커가 사라지면
  // hookInstaller 버전비교가 번들을 0.0.0으로 읽어 기존 설치본을 영영 갱신하지 않는다(주입 미동작).
  // bundleBin이 번들 출력에 마커를 다시 주입해야 한다.
  it('번들 출력에 헬퍼 버전 마커가 남아 install 버전비교가 동작한다', async () => {
    const src = await fsp.readFile(bundlePath, 'utf8');
    assert.match(src, /@agentbridge-helper-version \d+\.\d+\.\d+/);
  });
});

describe('helper inject — 매 턴 다섯 턴 블록 (0.11.0 spec/01 §3)', () => {
  let tmp: string;
  let bundlePath: string;
  let wsDir: string;

  before(async function () {
    this.timeout(30000);
    tmp = await fsp.mkdtemp(join(tmpdir(), 'ab-proposal-'));
    const userData = join(tmp, 'userdata');
    await fsp.mkdir(join(userData, 'bin'), { recursive: true });
    bundlePath = bundleHelperInto(userData);
    wsDir = join(userData, 'workspaces', 'ws-1');
    await fsp.mkdir(wsDir, { recursive: true });
  });

  after(async () => {
    if (tmp) await fsp.rm(tmp, { recursive: true, force: true });
  });

  function fire(event: string, payload: Record<string, unknown>, session: string, agent = 'claude'): any {
    const out = execFileSync('node', [bundlePath, 'inject', '--agent', agent, '--event', event], {
      input: JSON.stringify(payload),
      encoding: 'utf8',
      env: { ...process.env, AGENTBRIDGE_WS_DIR: wsDir, AGENTBRIDGE_WS_SESSION: session },
    });
    return JSON.parse(out);
  }

  function turnCtx(session: string): string {
    return fire('UserPromptSubmit', { prompt: 'hi' }, session).hookSpecificOutput.additionalContext as string;
  }

  function stops(session: string, n: number, agent = 'claude'): void {
    for (let i = 0; i < n; i++) fire('Stop', { session_id: 'x', conversationId: 'c' }, session, agent);
  }

  async function count(session: string): Promise<number> {
    const raw = await fsp.readFile(join(wsDir, 'sessions', session, 'turn-count.json'), 'utf8');
    return JSON.parse(raw).count;
  }

  it('Stop이 턴을 세고 StopFailure는 세지 않는다', async () => {
    stops('sess-count', 3);
    assert.equal(await count('sess-count'), 3);
    fire('StopFailure', { session_id: 'x' }, 'sess-count');
    assert.equal(await count('sess-count'), 3);
  });

  it('보통 턴에는 아무것도 싣지 않는다', () => {
    assert.equal(turnCtx('sess-plain'), '');
  });

  it('네 턴에는 안 붙고 다섯 턴 뒤에 붙고, 여섯 턴째에는 빠진다', () => {
    const s = 'sess-five';
    stops(s, 4);
    assert.equal(turnCtx(s), '');
    stops(s, 1);
    const ctx = turnCtx(s);
    assert.match(ctx, /Look back over the last five turns against the bar in the `Recording something`\nsection of the `agentbridge-cli` skill\./);
    assert.match(ctx, /^<agentbridge-context>/);
    stops(s, 1);
    assert.equal(turnCtx(s), '');
  });

  it('agy는 한 턴의 첫 호출에서만 싣고, 순번을 못 읽으면 막지 않는다', () => {
    const s = 'sess-agy';
    stops(s, 5, 'agy');
    const first = fire('PreInvocation', { conversationId: 'c', invocationNum: 0 }, s, 'agy');
    assert.match(first.injectSteps[0].ephemeralMessage, /last five turns/);
    for (const n of [1, 2, 7]) {
      assert.deepEqual(fire('PreInvocation', { conversationId: 'c', invocationNum: n }, s, 'agy'), {});
    }
    assert.equal(fire('PreInvocation', { conversationId: 'c' }, s, 'agy').injectSteps.length, 1);
    // 다섯 턴째가 아니면 첫 호출에도 싣지 않는다.
    assert.deepEqual(fire('PreInvocation', { conversationId: 'c', invocationNum: 0 }, 'sess-agy-plain', 'agy'), {});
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

  it('claude UserPromptSubmit — turn-start.json을 쓴다', async () => {
    const token = 'sess-claude-start';
    run('claude', 'UserPromptSubmit', JSON.stringify({ prompt: 'hi', session_id: 's-claude' }), token);
    const s = await readTurnStart(token);
    assert.equal(s.agent, 'claude');
    assert.equal(s.event, 'UserPromptSubmit');
    assert.equal(typeof s.at, 'number');
  });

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

  // 주입을 건너뛰는 호출에서도 신호는 남아야 한다. 호스트의 턴 판정이 이 파일을 보기 때문이다.
  it('agy 두 번째 호출도 turn-start.json은 갱신한다', async () => {
    const token = 'sess-agy-repeat';
    run('agy', 'PreInvocation', JSON.stringify({ conversationId: 'c-agy', invocationNum: 2 }), token);
    const s = await readTurnStart(token);
    assert.equal(s.agent, 'agy');
    assert.equal(typeof s.at, 'number');
  });

  it('토큰 env가 없으면 무동작 — 세션 폴더 자체가 안 생긴다', async () => {
    run('claude', 'UserPromptSubmit', JSON.stringify({ prompt: 'hi' }), undefined, 'ws-notoken');
    const sessionsDir = join(userData, 'workspaces', 'ws-notoken', 'sessions');
    await assert.rejects(() => fsp.stat(sessionsDir));
  });
});
