// 0.6.0 — 웹뷰 HTML 자체를 한 번 훑는다.
//
// 웹뷰 스크립트는 템플릿 문자열 안이라 tsc도 mocha도 안 본다. 게다가 소스를 눈으로 읽는 것으로는
// 부족하다 — 템플릿이 평가되고 나서야 깨지는 종류가 있다(작은따옴표 안에 들어간 진짜 줄바꿈으로
// 스크립트 전체가 죽은 적이 있다). 그래서 실제로 만들어진 HTML에서 스크립트를 뽑아 파서에 태운다.
import { strict as assert } from 'assert';
import { SessionsViewProvider } from '../src/views/sessionsView';
import { fakeCore, listItem } from './fakeCoreApi';

const webview = {
  cspSource: 'vscode-webview://stub',
  asWebviewUri: () => ({ toString: () => 'https://webview/assets' }),
};

function html(): string {
  const provider = new SessionsViewProvider(
    { fsPath: '/ext/assets', toString: () => 'file:///ext/assets' } as never,
    fakeCore().api,
    { get: () => [], update: async () => undefined } as never,
    { open: () => undefined, rename: () => undefined, delete: () => undefined, setPinned: () => undefined },
  );
  return (provider as unknown as { buildHtml(w: unknown): string }).buildHtml(webview);
}

function scriptBody(doc: string): string {
  const m = /<script nonce="[^"]+">([\s\S]*?)<\/script>/.exec(doc);
  assert.ok(m, '스크립트를 찾지 못했다');
  return m[1];
}

describe('views/sessionsView HTML', () => {
  const doc = html();

  it('스크립트가 문법 오류 없이 파싱된다', () => {
    // new Function은 파싱만 한다 — 실행하지 않으므로 DOM이 없어도 된다.
    assert.doesNotThrow(() => new Function(scriptBody(doc)));
  });

  it('스크립트가 하나뿐이다', () => {
    assert.equal(doc.split('<script').length - 1, 1);
  });

  it('채우지 못한 템플릿 자리가 남지 않는다', () => {
    assert.equal(/\$\{/.test(doc), false);
  });

  it('CSP가 nonce로 스크립트를 잠근다', () => {
    const csp = /content="([^"]+)"/.exec(doc)?.[1] ?? '';
    assert.match(csp, /default-src 'none'/);
    assert.match(csp, /script-src 'nonce-[^']+'/);
    assert.equal(csp.includes("'unsafe-inline'"), false);
  });

  it('그릴 자리 넷을 모두 만든다', () => {
    for (const id of ['usage', 'list', 'tip', 'menu']) {
      assert.ok(doc.includes(`id="${id}"`), `${id}가 없다`);
    }
  });
});

// ── 이벤트로 다시 그린다(폴링 없음) ──
describe('views/sessionsView — core 이벤트', () => {
  const tick = (): Promise<void> => new Promise((r) => setImmediate(r));
  const storage = { get: () => [], update: async () => undefined } as never;

  function mount(impl: Parameters<typeof fakeCore>[0]) {
    const core = fakeCore({ 'settings.get': () => ({ values: { 'experimental.coordinator': false } as never, errors: [] }), ...impl });
    const provider = new SessionsViewProvider(
      { fsPath: '/ext/assets', toString: () => 'file:///ext/assets' } as never,
      core.api,
      storage,
      { open: () => undefined, rename: () => undefined, delete: () => undefined, setPinned: () => undefined },
    );
    const posted: Array<{ type: string; rows?: Array<{ sessionId: string }>; strip?: { meters: unknown[] } }> = [];
    let onMessage: (m: unknown) => void = () => undefined;
    let onDispose: () => void = () => undefined;
    provider.subscribe();
    provider.resolveWebviewView({
      visible: true,
      webview: {
        options: {}, html: '', cspSource: 'csp',
        asWebviewUri: () => ({ toString: () => 'x' }),
        onDidReceiveMessage: (cb: (m: unknown) => void) => { onMessage = cb; return { dispose() {} }; },
        postMessage: (m: never) => { posted.push(m); return Promise.resolve(true); },
      },
      onDidChangeVisibility: () => ({ dispose() {} }),
      onDidDispose: (cb: () => void) => { onDispose = cb; return { dispose() {} }; },
    } as never);
    return { core, posted, provider, ready: () => onMessage({ type: 'ready' }), dispose: () => onDispose() };
  }
  const rowsOf = (posted: ReturnType<typeof mount>['posted']) => posted.filter((m) => m.type === 'rows').at(-1)?.rows?.map((r) => r.sessionId);

  it('sessions.changed가 오면 session.list를 다시 받아 행을 다시 그린다', async () => {
    let items = [listItem('a')];
    const { core, posted, ready } = mount({
      'session.list': () => items,
      'usage.get': () => ({ snapshots: [] }),
      'usage.refresh': () => ({ snapshots: [] }),
    });
    ready();
    await tick();
    assert.deepEqual(rowsOf(posted), ['a']);
    items = [listItem('a'), listItem('b', { parentSessionId: 'a' })];
    core.emit('sessions.changed', { workspaceId: 'w1' });
    await tick();
    assert.deepEqual(rowsOf(posted), ['a', 'b']);
  });

  // 잡는 결함: 코디네이터를 껐는데 고정 메뉴가 남거나, 켠 뒤에도 나오지 않는다(spec/02 2.2절).
  it('고정 메뉴는 코디네이터를 켠 동안에만 둔다', async () => {
    let on = false;
    const { core, posted, ready } = mount({
      'session.list': () => [listItem('a')],
      'settings.get': () => ({ values: { 'experimental.coordinator': on } as never, errors: [] }),
      'usage.get': () => ({ snapshots: [] }),
    });
    const canPin = () => posted.filter((x) => x.type === 'rows').at(-1)?.rows?.map((r) => (r as { canPin?: boolean }).canPin);
    ready();
    await tick();
    assert.deepEqual(canPin(), [false]);
    on = true;
    core.emit('sessions.changed', { workspaceId: 'w1' });
    await tick();
    assert.deepEqual(canPin(), [true]);
  });

  it('다른 워크스페이스의 sessions.changed는 무시한다', async () => {
    const { core, posted, ready } = mount({
      'session.list': () => [listItem('a')],
      'usage.get': () => ({ snapshots: [] }),
      'usage.refresh': () => ({ snapshots: [] }),
    });
    ready();
    await tick();
    const before = core.calls.filter((c) => c.method === 'session.list').length;
    core.emit('sessions.changed', { workspaceId: 'other' });
    await tick();
    assert.equal(core.calls.filter((c) => c.method === 'session.list').length, before);
    assert.ok(posted.length > 0);
  });

  it('usage.changed가 오면 사용량 줄을 다시 그린다', async () => {
    let snapshots: unknown[] = [];
    const { core, posted, ready } = mount({
      'session.list': () => [],
      'usage.get': () => ({ snapshots }) as never,
      'usage.refresh': () => ({ snapshots }) as never,
    });
    ready();
    await tick();
    assert.equal(posted.filter((m) => m.type === 'usage').at(-1)?.strip?.meters.length, 0);
    snapshots = [{ cli: 'claude', planName: null, windows: [{ id: 'session', usedPercent: 10, resetsAt: null }], fetchedAt: 1, status: 'ok' }];
    core.emit('usage.changed');
    await tick();
    assert.equal(posted.filter((m) => m.type === 'usage').at(-1)?.strip?.meters.length, 1);
  });

  it('다시 붙으면 목록을 새로 받는다', async () => {
    let items = [listItem('a')];
    const { core, posted, ready } = mount({
      'session.list': () => items,
      'usage.get': () => ({ snapshots: [] }),
      'usage.refresh': () => ({ snapshots: [] }),
    });
    ready();
    await tick();
    items = [listItem('z')];
    core.connect({ reconnect: true });
    await tick();
    assert.deepEqual(rowsOf(posted), ['z']);
  });
});

describe('views/sessionsView — 탭 연동·새로고침·웹뷰 폐기', () => {
  const tick = (): Promise<void> => new Promise((r) => setImmediate(r));
  const storage = { get: () => [], update: async () => undefined } as never;
  const make = (impl: Parameters<typeof fakeCore>[0]) => {
    const core = fakeCore({ 'settings.get': () => ({ values: { 'experimental.coordinator': false } as never, errors: [] }), ...impl });
    const provider = new SessionsViewProvider(
      { fsPath: '/ext', toString: () => 'file:///ext' } as never, core.api, storage,
      { open: () => undefined, rename: () => undefined, delete: () => undefined, setPinned: () => undefined },
    );
    const posted: Array<{ type: string; id?: string }> = [];
    let onDispose: () => void = () => undefined;
    return {
      core, provider, posted, dispose: () => onDispose(),
      mount: () => provider.resolveWebviewView({
        visible: true,
        webview: {
          options: {}, html: '', cspSource: 'csp', asWebviewUri: () => ({ toString: () => 'x' }),
          onDidReceiveMessage: () => ({ dispose() {} }),
          postMessage: (m: never) => { posted.push(m); return Promise.resolve(true); },
        },
        onDidChangeVisibility: () => ({ dispose() {} }),
        onDidDispose: (cb: () => void) => { onDispose = cb; return { dispose() {} }; },
      } as never),
    };
  };
  const base = { 'session.list': () => [], 'usage.get': () => ({ snapshots: [] }), 'usage.refresh': () => ({ snapshots: [] }) };

  it('세션 탭이 활성화되면 그 행을 고르라고 웹뷰에 보낸다', () => {
    const { provider, posted, mount } = make(base);
    let fire: (e: { sessionId: string }) => void = () => undefined;
    provider.subscribe(((l: (e: { sessionId: string }) => void) => { fire = l; return { dispose() {} }; }) as never);
    mount();
    fire({ sessionId: 's9' });
    assert.deepEqual(posted.filter((m) => m.type === 'select'), [{ type: 'select', id: 's9' }]);
  });

  it('새로고침 명령은 세션 목록과 함께 사용량도 강제로 다시 받는다', async () => {
    const { core, provider, mount } = make(base);
    mount();
    await provider.refreshAll();
    assert.ok(core.calls.some((c) => c.method === 'session.list'));
    assert.ok(core.calls.some((c) => c.method === 'usage.refresh'));
  });

  it('웹뷰가 폐기되면 그 핸들로 더는 보내지 않는다', async () => {
    const { core, posted, dispose, provider, mount } = make(base);
    provider.subscribe();
    mount();
    await tick();
    const before = posted.length;
    dispose();
    core.emit('usage.changed');
    provider.select('x');
    await tick();
    assert.equal(posted.length, before);
  });
});
