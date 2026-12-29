// Context 패널·장기 기억 — core 이벤트로 다시 그리고(폴링·fs.watch 없음), 훅 꺼짐 표시는 hooks.changed로 바뀐다.
import { strict as assert } from 'assert';
import * as vscode from 'vscode';
import type { ContextGetResult } from '@ergane/ui/protocol';
import { MemoryPanelProvider } from '../src/views/memoryPanel';
import { ProfileSection } from '../src/views/profilePanel';
import { CoreRequestError } from '../src/core/coreClient';
import { fakeCore } from './fakeCoreApi';

const tick = (): Promise<void> => new Promise((r) => setImmediate(r));

const ir = (goal: string) => ({
  contextId: 'c',
  meta: { createdAt: 'a', updatedAt: '2026-08-31T00:00:00.000Z', lastModel: 'claude', workspacePath: '/repo' },
  intent: { goal }, decisions: [], files: [], commands: [{ cmd: 'npm run typecheck', status: 'ok' }], tests: [], pending: [],
});

const ctx = (over: Partial<ContextGetResult> = {}): ContextGetResult =>
  ({ ir: ir('goal') as never, irSource: 'current', turns: [], snapshots: [], hooks: [], ...over });

function mount(impl: Parameters<typeof fakeCore>[0]) {
  const core = fakeCore({
    'memory.list': () => ({ global: [], project: [], projectKey: 'k' }),
    'memory.paths': () => ({ global: '/g/docs', project: '/p/docs' }),
    ...impl,
  });
  const profile = new ProfileSection(core.api);
  const provider = new MemoryPanelProvider({ get: () => undefined, update: async () => undefined } as never, profile, core.api);
  const posted: Array<Record<string, unknown>> = [];
  let onDispose: () => void = () => undefined;
  provider.subscribe();
  provider.resolveWebviewView(
    {
      visible: true,
      webview: {
        options: {}, html: '', cspSource: 'csp',
        onDidReceiveMessage: () => ({ dispose() {} }),
        postMessage: (m: never) => { posted.push(m); return Promise.resolve(true); },
      },
      onDidChangeVisibility: () => ({ dispose() {} }),
      onDidDispose: (cb: () => void) => { onDispose = cb; return { dispose() {} }; },
    } as never,
    {} as never,
    {} as never,
  );
  return { core, posted, profile, provider, dispose: () => onDispose() };
}
const lastData = (posted: Array<Record<string, unknown>>) => posted.filter((m) => m.type === 'ir:data').at(-1) as
  | { ir: { intent: { goal: string }; commands: Array<{ head: string }> } | null; turns: unknown[]; archives: unknown[]; hookDisabled: Array<{ model: string }> }
  | undefined;

describe('MemoryPanelProvider', () => {
  it('context.changed가 오면 context.get을 다시 받아 IR을 보낸다', async () => {
    let goal = 'first';
    const { core, posted } = mount({ 'context.get': () => ctx({ ir: ir(goal) as never }) });
    core.connect();
    await tick();
    assert.equal(lastData(posted)?.ir?.intent.goal, 'first');
    goal = 'second';
    core.emit('context.changed', { workspaceId: 'w1' });
    await tick();
    assert.equal(lastData(posted)?.ir?.intent.goal, 'second');
  });

  it('다른 워크스페이스의 context.changed는 무시한다', async () => {
    const { core } = mount({ 'context.get': () => ctx() });
    core.connect();
    await tick();
    const before = core.calls.filter((c) => c.method === 'context.get').length;
    core.emit('context.changed', { workspaceId: 'other' });
    await tick();
    assert.equal(core.calls.filter((c) => c.method === 'context.get').length, before);
  });

  it('hooks.changed가 오면 훅 꺼짐 표시가 바뀐다', async () => {
    let hooks: ContextGetResult['hooks'] = [];
    const { core, posted } = mount({ 'context.get': () => ctx({ hooks }) });
    core.connect();
    await tick();
    assert.deepEqual(lastData(posted)?.hookDisabled, []);
    hooks = [{ harness: 'codex', kind: 'install', reason: '설치 실패' }];
    core.emit('hooks.changed');
    await tick();
    assert.deepEqual(lastData(posted)?.hookDisabled, [{ model: 'codex', reason: '설치 실패' }]);
  });

  it('명령 줄의 접힌 형태와 최신순 턴을 그대로 보낸다', async () => {
    const turns = [{ id: 't2' }, { id: 't1' }] as never;
    const { core, posted } = mount({ 'context.get': () => ctx({ turns }) });
    core.connect();
    await tick();
    const d = lastData(posted);
    assert.equal(d?.ir?.commands[0].head, 'npm run');
    assert.deepEqual((d?.turns as Array<{ id: string }>).map((t) => t.id), ['t2', 't1']);
  });

  it('IR이 스냅샷에서 왔으면 그 스냅샷은 이전 스냅샷 목록에서 뺀다', async () => {
    const snap = (name: string) => ({ name, archivedAt: 'x', turnCount: 1, ir: ir(name) }) as never;
    const { core, posted } = mount({
      'context.get': () => ctx({ irSource: 'snapshot', snapshots: [snap('newest'), snap('older')] }),
    });
    core.connect();
    await tick();
    assert.deepEqual((lastData(posted)?.archives as Array<{ intentGoal: string }>).map((a) => a.intentGoal), ['older']);
  });

  it('memory.changed가 오면 기억 목록을 다시 받는다', async () => {
    const { core, posted } = mount({ 'context.get': () => ctx() });
    core.emit('memory.changed');
    await tick();
    assert.ok(posted.some((m) => m.type === 'ltm:data'));
    assert.ok(core.calls.some((c) => c.method === 'memory.list'));
  });

  it('요약 실행은 context.refine을 부르고 진행 표시를 켰다 끈다', async () => {
    const info: string[] = [];
    const win = vscode.window as unknown as { showInformationMessage: (m: string) => Promise<undefined> };
    const real = win.showInformationMessage;
    win.showInformationMessage = async (m) => { info.push(m); return undefined; };
    try {
      const { core, posted, provider } = mount({
        'context.get': () => ctx(), 'context.refine': () => ({ outcome: 'success', harness: 'claude' }),
      });
      await provider.runRefine();
      assert.deepEqual(core.calls.find((c) => c.method === 'context.refine')?.params, { workspaceId: 'w1' });
      assert.deepEqual(posted.filter((m) => m.type === 'ir:refining').map((m) => m.active), [true, false]);
      assert.match(info[0], /Summary complete/);
    } finally {
      win.showInformationMessage = real;
    }
  });
});

describe('ProfileSection', () => {
  const entry = (name: string, path: string, pinned = false) => ({ name, description: '', type: 'user', pinned, path }) as never;

  it('기억 목록은 memory.list·memory.paths로 만들고 고정 먼저 정렬한다', async () => {
    const { core, posted } = mount({
      'memory.list': () => ({ global: [entry('a', '/g/docs/a.md'), entry('b', '/g/docs/b.md', true)], project: [], projectKey: 'k' }),
    });
    core.emit('memory.changed');
    await tick();
    const data = posted.filter((m) => m.type === 'ltm:data').at(-1) as { global: { docs: Array<{ name: string }>; profileDir: string } };
    assert.deepEqual(data.global.docs.map((d) => d.name), ['b', 'a']);
    assert.equal(data.global.profileDir, '/g');
  });

  it('고정 토글은 경로를 이름으로 바꿔 memory.setPinned로 보낸다', async () => {
    const { core, profile } = mount({
      'memory.list': () => ({ global: [entry('a', '/g/docs/a.md')], project: [], projectKey: 'k' }),
      'memory.setPinned': () => ({}),
    });
    await profile.handleMessage({ type: 'ltm:list' });
    await profile.handleMessage({ type: 'doc:pin', path: '/g/docs/a.md', pinned: true, scope: 'global' });
    assert.deepEqual(core.calls.find((c) => c.method === 'memory.setPinned')?.params, {
      scope: 'global', name: 'a', pinned: true, workspaceId: 'w1',
    });
  });

  it('목록에 없는 경로는 고정도 열기도 하지 않는다', async () => {
    const { core, profile } = mount({
      'memory.list': () => ({ global: [entry('a', '/g/docs/a.md')], project: [], projectKey: 'k' }),
      'memory.setPinned': () => ({}),
    });
    await profile.handleMessage({ type: 'ltm:list' });
    await profile.handleMessage({ type: 'doc:pin', path: '/etc/passwd', pinned: true, scope: 'global' });
    assert.equal(core.calls.some((c) => c.method === 'memory.setPinned'), false);
  });
});

describe('Context 패널 HTML', () => {
  const doc = (): string => {
    const core = fakeCore();
    const provider = new MemoryPanelProvider(
      { get: () => undefined, update: async () => undefined } as never,
      new ProfileSection(core.api),
      core.api,
    );
    return (provider as unknown as { buildHtml(w: unknown): string }).buildHtml({ cspSource: 'csp' });
  };

  it('렌더된 스크립트(Context와 장기 기억 둘)가 문법 오류 없이 파싱된다', () => {
    const scripts = [...doc().matchAll(/<script nonce="[^"]+">([\s\S]*?)<\/script>/g)].map((m) => m[1]);
    assert.equal(scripts.length, 2);
    for (const body of scripts) assert.doesNotThrow(() => new Function(body));
  });

  it('채우지 못한 템플릿 자리가 남지 않는다', () => {
    assert.equal(/\$\{/.test(doc()), false);
  });
});

describe('보드 웹뷰 HTML', () => {
  it('스크립트는 nonce를 단 외부 파일 하나이고 인라인 스크립트가 없다', () => {
    const { BoardViewProvider } = require('../src/views/boardView') as typeof import('../src/views/boardView');
    const p = new BoardViewProvider({ fsPath: '/ext', toString: () => 'file:///ext' } as never, fakeCore().api);
    const html = (p as unknown as { buildHtml(w: unknown): string }).buildHtml({
      cspSource: 'csp', asWebviewUri: () => ({ toString: () => 'https://webview/out/boardWebview.js' }),
    });
    assert.equal((html.match(/<script/g) ?? []).length, 1);
    assert.match(html, /<script nonce="[^"]+" src="https:\/\/webview\/out\/boardWebview\.js"><\/script>/);
    assert.equal(/\$\{/.test(html), false);
  });
});

describe('Context 패널 — 속성 값 이스케이프', () => {
  // 브라우저의 textContent→innerHTML처럼 &, <, >만 바꾸고 따옴표는 그대로 두는 가짜 document.
  const fakeDocument = {
    createElement: () => {
      let text = '';
      return {
        set textContent(v: string) { text = v; },
        get innerHTML() { return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;'); },
      };
    },
  };
  const esc = (): ((s: unknown) => string) => {
    const core = fakeCore();
    const provider = new MemoryPanelProvider({ get: () => undefined, update: async () => undefined } as never, new ProfileSection(core.api), core.api);
    const html = (provider as unknown as { buildHtml(w: unknown): string }).buildHtml({ cspSource: 'csp' });
    const src = /function esc\(s\) \{[\s\S]*?\n    \}/.exec(html)?.[0];
    assert.ok(src, 'esc 함수를 찾지 못했다');
    return new Function('document', `${src}; return esc;`)(fakeDocument) as (s: unknown) => string;
  };

  it('따옴표가 든 도구 인자·경로를 title="…"에 넣어도 속성이 끝나지 않는다', () => {
    const out = esc()('git commit -m "x" && echo \'y\' <b>');
    assert.equal(/["']/.test(out), false, out);
    assert.equal(out.includes('<'), false);
    const markup = '<span title="' + out + '">t</span>';
    assert.equal((markup.match(/"/g) ?? []).length, 2, '속성의 따옴표는 여는 것과 닫는 것 둘뿐이다');
  });

  it('null은 빈 글이다', () => {
    assert.equal(esc()(null), '');
  });
});

describe('MemoryPanelProvider — 정제 시한·웹뷰 폐기', () => {
  it('정제 요청이 시한을 넘기면 실패 오류를 띄우지 않고 진행 표시만 끄며, 뒤의 context.changed가 결과를 다시 그린다', async () => {
    const errors: string[] = [];
    const win = vscode.window as unknown as Record<string, (m: string) => Promise<undefined>>;
    const real = { e: win.showErrorMessage, i: win.showInformationMessage };
    const info: string[] = [];
    win.showErrorMessage = async (m) => { errors.push(m); return undefined; };
    win.showInformationMessage = async (m) => { info.push(m); return undefined; };
    try {
      let goal = 'old';
      const { core, posted, provider } = mount({
        'context.get': () => ctx({ ir: ir(goal) as never }),
        'context.refine': () => { throw new CoreRequestError('시한을 넘겼다', 'timeout'); },
      });
      const getsBefore = core.calls.filter((c) => c.method === 'context.get').length;
      await provider.runRefine();
      assert.deepEqual(errors, []);
      assert.equal(info.length, 0, '시한 실패는 알림을 띄우지 않는다');
      assert.equal(core.calls.filter((c) => c.method === 'context.get').length, getsBefore, '곧바로 다시 읽지 않는다');
      assert.deepEqual(posted.filter((m) => m.type === 'ir:refining').map((m) => m.active), [true, false]);
      goal = 'refined';
      core.emit('context.changed', { workspaceId: 'w1' });
      await tick();
      assert.equal(lastData(posted)?.ir?.intent.goal, 'refined');
    } finally {
      win.showErrorMessage = real.e;
      win.showInformationMessage = real.i;
    }
  });

  it('웹뷰가 폐기되면 그 핸들로 더는 보내지 않는다', async () => {
    const { core, posted, dispose } = mount({ 'context.get': () => ctx() });
    core.connect();
    await tick();
    const before = posted.length;
    dispose();
    core.emit('hooks.changed');
    core.emit('memory.changed');
    await tick();
    assert.equal(posted.length, before);
  });
});
