// 0.7.0 HTML 뷰어 — 웹뷰 HTML 자체를 한 번 훑는다.
//
// 웹뷰 스크립트는 템플릿 문자열 안이라 tsc도 mocha도 안 본다. 소스를 눈으로 읽는 것으로는
// 부족하다 — 템플릿이 평가되고 나서야 깨지는 종류가 있다. 그래서 실제로 만들어진 HTML에서
// 스크립트를 뽑아 파서에 태운다(sessionsView.test.ts와 같은 방식).
import { strict as assert } from 'assert';
import { buildViewerHtml, pageTitle, serveTarget, sourceTarget, isPickedElement, HtmlViewerProvider } from '../src/views/viewerPanel';
import * as vscode from 'vscode';
import { fakeCore } from './fakeCoreApi';
import { runWebviewScript } from './webviewHarness';

const ASSETS = {
  claude: 'https://webview/media/logos/claude.svg',
  codex: 'https://webview/media/logos/codex.svg',
  agy: 'https://webview/media/logos/agy.svg',
  opencode: 'https://webview/media/logos/opencode.svg',
  hermes: 'https://webview/media/logos/hermes.svg',
  brand: 'https://webview/media/mark-dark.svg',
};
const CSP = "'self' https://*.cdn";

const build = (port?: number, src = 'http://127.0.0.1:51234/docs/a.html'): string =>
  buildViewerHtml(ASSETS, CSP, port, src);

function scriptBody(doc: string): string {
  const m = /<script nonce="[^"]+">([\s\S]*?)<\/script>/.exec(doc);
  assert.ok(m, '스크립트를 찾지 못했다');
  return m[1];
}

describe('views/viewerPanel HTML', () => {
  it('1단계 기동 화면에는 iframe이 없고 출처를 보고한다', () => {
    const doc = build(undefined);
    assert.equal(doc.includes('<iframe'), false);
    assert.match(doc, /postMessage\(\{ t: 'origin', origin: window\.origin \}\)/);
    assert.equal(/frame-src/.test(doc), false);
  });

  it('2단계 화면은 받은 포트만 frame-src에 넣는다', () => {
    const csp = /content="([^"]+)"/.exec(build(51234))?.[1] ?? '';
    assert.match(csp, /frame-src http:\/\/127\.0\.0\.1:51234;/);
    assert.equal(csp.includes('127.0.0.1:*'), false);
    assert.match(csp, /default-src 'none'/);
    assert.equal(csp.includes("'unsafe-inline'"), false);
    assert.match(csp, /script-src 'nonce-/);
  });

  it('이미지는 웹뷰 출처에서만 받는다', () => {
    // 로고를 그리려면 img-src가 필요하다. 열어 주는 것은 웹뷰 자신의 출처뿐이다.
    const csp = /content="([^"]+)"/.exec(build(51234))?.[1] ?? '';
    assert.ok(csp.includes(`img-src ${CSP};`), csp);
  });

  it('iframe이 서버 주소를 가리킨다', () => {
    assert.match(
      build(51234),
      /<iframe id="frame" src="http:\/\/127\.0\.0\.1:51234\/docs\/a\.html"/,
    );
  });

  it('두 단계 모두 브랜드 로고를 싣는다', () => {
    for (const doc of [build(undefined), build(51234)]) {
      assert.ok(doc.includes(ASSETS.brand), '브랜드 로고가 없다');
    }
  });

  it('모델 로고 셋을 스크립트가 들고 있다', () => {
    const body = scriptBody(build(51234));
    for (const url of [ASSETS.claude, ASSETS.codex, ASSETS.agy]) {
      assert.ok(body.includes(url), `${url}가 없다`);
    }
  });

  it('스크립트가 문법 오류 없이 파싱된다', () => {
    for (const doc of [build(undefined), build(51234)]) {
      assert.doesNotThrow(() => new Function(scriptBody(doc)));
    }
  });

  it('스크립트가 하나뿐이다', () => {
    assert.equal(build(51234).split('<script').length - 1, 1);
  });

  it('채우지 못한 템플릿 자리가 남지 않는다', () => {
    assert.equal(/\$\{/.test(build(51234)), false);
    assert.equal(/\$\{/.test(build(undefined)), false);
  });

  it('그릴 자리를 모두 만든다', () => {
    const doc = build(51234);
    const ids = [
      'stage', 'frame', 'state', 'load', 'msg', 'again',
      'panel', 'nub', 'who', 'pickbtn', 'drop', 'x', 'note', 'more', 'brief', 'detail', 'warn', 'send',
      'scrim', 'modal', 'list', 'none',
      'bar', 'sw', 'lab', 'fresh', 'why', 'sess',
    ];
    for (const id of ids) {
      assert.ok(doc.includes(`id="${id}"`), `${id}가 없다`);
    }
  });

  it('안에서 온 메시지와 익스텐션 메시지를 출처로 가른다', () => {
    assert.match(scriptBody(build(51234)), /e\.origin !== SERVER_ORIGIN/);
  });

  it('iframe으로 보낼 때 targetOrigin을 준다', () => {
    const body = scriptBody(build(51234));
    assert.match(body, /frame\.contentWindow\.postMessage\(m, SERVER_ORIGIN\)/);
    assert.match(body, /ab: 'mode'/);
  });

  it('에이전트 모드 여부를 익스텐션에 알린다', () => {
    // 모드 동안 다시 그리기를 미루는 판정이 이 신호에 걸려 있다(0.8.0 spec/01 §3).
    assert.match(scriptBody(build(51234)), /t: 'mode', on: on/);
  });

  it('상태 화면의 재시도가 익스텐션에 닿는다', () => {
    for (const doc of [build(undefined), build(51234)]) {
      assert.match(scriptBody(doc), /t: 'retry'/);
    }
  });

  it('탭 제목은 지금 페이지의 파일 이름이다', () => {
    assert.equal(pageTitle('/w/docs/b.html'), 'b.html');
  });

  it('소스 보기는 지금 페이지를 열고 탭의 파일로 닫는다', () => {
    assert.deepEqual(
      sourceTarget({ uri: '/w/a.html', page: '/w/b.html' }, () => true),
      { open: '/w/b.html', close: '/w/a.html' },
    );
  });

  it('지금 페이지가 지워졌으면 탭의 파일을 연다', () => {
    assert.deepEqual(
      sourceTarget({ uri: '/w/a.html', page: '/w/b.html' }, () => false),
      { open: '/w/a.html', close: '/w/a.html' },
    );
  });

  // 작업 영역이 /repo와 /repo/.dev_view(안에 docs → ../docs 바로가기)를 함께 연 모습이다.
  const folderOf = (folders: string[]) => (p: string) =>
    folders.filter((f) => p.startsWith(f + '/')).sort((a, b) => b.length - a.length)[0];

  it('바로가기로 연 파일은 실제 위치를 품은 폴더에서 내보낸다', () => {
    const real = (p: string) => p.replace('/repo/.dev_view/docs/', '/repo/docs/');
    assert.deepEqual(
      serveTarget('/repo/.dev_view/docs/m/a.html', folderOf(['/repo', '/repo/.dev_view']), real),
      { root: '/repo', file: '/repo/docs/m/a.html' },
    );
  });

  it('실제 위치를 품은 폴더가 없으면 연 경로의 폴더에서 내보낸다', () => {
    const real = (p: string) => p.replace('/link/', '/elsewhere/');
    assert.deepEqual(serveTarget('/link/a.html', folderOf(['/link']), real), {
      root: '/link',
      file: '/link/a.html',
    });
  });

  it('2단계 바에 이동·배율이 있다', () => {
    const doc = build(51234);
    for (const id of ['back', 'fwd', 'reload', 'zout', 'pct', 'zin']) {
      assert.match(doc, new RegExp(`id="${id}"`));
    }
  });

  it('새로고침은 iframe 주소를 다시 넣지 않는다', () =>
    assert.doesNotMatch(scriptBody(build(51234)), /frame\.src\s*=/));

  it('창 전체 기록을 거스르지 않는다', () =>
    assert.doesNotMatch(
      scriptBody(build(51234)),
      /history\.(back|forward|go)\(|navigation\.(back|forward|traverseTo)\(/,
    ));
});

// ── core 뷰어와 이어지는 흐름 ──
describe('views/viewerPanel — core 뷰어', () => {
  const EL = (line: number) => ({ line, lineIsAncestor: false, selector: 'p', tag: 'p', text: 't' });
  const tick = (): Promise<void> => new Promise((r) => setImmediate(r));

  function mount(impl: Parameters<typeof fakeCore>[0]) {
    (vscode.workspace as unknown as { workspaceFolders: unknown }).workspaceFolders = [{ uri: { fsPath: '/repo' } }];
    const core = fakeCore({
      'viewer.open': () => ({ viewerId: 'v1', url: 'http://127.0.0.1:51234/docs/a.html' }),
      'viewer.close': () => ({}),
      ...impl,
    });
    const provider = new HtmlViewerProvider(
      { fsPath: '/ext', toString: () => 'file:///ext' } as never,
      core.api,
      (doc, el, note) => `${doc}|${el.line}|${note}`,
    );
    const posted: Array<Record<string, unknown>> = [];
    let onMessage: (m: unknown) => void = () => undefined;
    let onDispose: () => void = () => undefined;
    const panel = {
      title: 'a.html',
      webview: {
        options: {}, html: '', cspSource: 'csp',
        asWebviewUri: () => ({ toString: () => 'x' }),
        onDidReceiveMessage: (cb: (m: unknown) => void) => { onMessage = cb; return { dispose() {} }; },
        postMessage: (m: never) => { posted.push(m); return Promise.resolve(true); },
      },
      active: true,
      onDidChangeViewState: () => ({ dispose() {} }),
      onDidDispose: (cb: () => void) => { onDispose = cb; return { dispose() {} }; },
    };
    provider.resolveCustomEditor({ uri: { fsPath: '/repo/docs/a.html' } as never, dispose() {} }, panel as never);
    return { core, posted, panel, send: (m: unknown) => onMessage(m), dispose: () => onDispose() };
  }
  const origin = 'vscode-webview://abc';

  it('웹뷰 출처를 받으면 viewer.open으로 열고 받은 주소를 iframe에 싣는다', async () => {
    const { core, panel, send } = mount({});
    send({ t: 'origin', origin });
    await tick();
    assert.deepEqual(core.calls.find((c) => c.method === 'viewer.open')?.params, {
      root: '/repo', file: '/repo/docs/a.html', webviewOrigin: origin,
    });
    assert.match(panel.webview.html, /<iframe[^>]+src="http:\/\/127\.0\.0\.1:51234\/docs\/a\.html"/);
    assert.match(panel.webview.html, /frame-src http:\/\/127\.0\.0\.1:51234;/);
  });

  it('지금 페이지는 짚기 스크립트가 알려 준 주소를 viewer.resolve로 확인한 것만 받는다', async () => {
    const { core, panel, send } = mount({
      'viewer.resolve': (p) => {
        if (p.url.endsWith('/docs/b.html')) return { file: '/repo/docs/b.html' };
        throw new Error('not-found');
      },
    });
    send({ t: 'origin', origin });
    await tick();
    send({ t: 'pageReady', url: 'http://127.0.0.1:51234/docs/b.html?x=1#top' });
    await tick();
    assert.deepEqual(core.calls.find((c) => c.method === 'viewer.resolve')?.params, {
      viewerId: 'v1', url: 'http://127.0.0.1:51234/docs/b.html',
    });
    assert.equal(panel.title, 'b.html');
    send({ t: 'pageReady', url: 'http://127.0.0.1:51234/secret.html' });
    await tick();
    assert.equal(panel.title, 'b.html', '확인에 실패한 주소로 바뀌지 않는다');
  });

  // 잡는 결함: 웹뷰가 막힘을 알려 와도 호스트가 사용자에게 아무것도 보이지 않는다.
  it('웹뷰가 막힌 이동을 알리면 경고를 띄운다(주소는 120자까지)', async () => {
    const { send } = mount({});
    send({ t: 'origin', origin });
    await tick();
    const shown: unknown[][] = [];
    const win = vscode.window as unknown as { showWarningMessage: (...a: unknown[]) => Promise<undefined> };
    const orig = win.showWarningMessage;
    win.showWarningMessage = (...a) => (shown.push(a), Promise.resolve(undefined));
    try {
      send({ t: 'blocked', url: 'http://127.0.0.1:9999/' + 'x'.repeat(300) });
    } finally {
      win.showWarningMessage = orig;
    }
    assert.equal(shown.length, 1);
    assert.match(String(shown[0][0]), /^Blocked navigation outside the viewer: http:\/\/127\.0\.0\.1:9999\/x+$/);
    assert.ok(String(shown[0][0]).length <= 'Blocked navigation outside the viewer: '.length + 120);
  });

  it('viewer.fileChanged가 오면 다시 그리라고 하고, 에이전트 모드면 미뤄 둔다', async () => {
    const { core, posted, send } = mount({});
    send({ t: 'origin', origin });
    await tick();
    const exists = require('fs').existsSync;
    require('fs').existsSync = () => true;
    try {
      core.emit('viewer.fileChanged', { viewerId: 'other' });
      assert.equal(posted.some((m) => m.t === 'reload'), false);
      core.emit('viewer.fileChanged', { viewerId: 'v1' });
      assert.equal(posted.some((m) => m.t === 'reload'), true);
      send({ t: 'mode', on: true });
      core.emit('viewer.fileChanged', { viewerId: 'v1' });
      assert.equal(posted.at(-1)?.t, 'stale');
    } finally {
      require('fs').existsSync = exists;
    }
  });

  it('뷰어 탭을 닫으면 viewer.close를 부른다', async () => {
    const { core, send, dispose } = mount({});
    send({ t: 'origin', origin });
    await tick();
    dispose();
    await tick();
    assert.deepEqual(core.calls.find((c) => c.method === 'viewer.close')?.params, { viewerId: 'v1' });
  });

  it('core가 다시 떠서 붙으면(reconnect) 뷰어를 닫고 기동 화면부터 다시 건다', async () => {
    const { core, panel, send } = mount({});
    send({ t: 'origin', origin });
    await tick();
    core.connect({ reconnect: true });
    await tick();
    assert.ok(core.calls.some((c) => c.method === 'viewer.close'));
    assert.equal(/<iframe/.test(panel.webview.html), false);
  });

  it('다른 화면이 연 격리 서브가 cwd와 함께 후보에 오르고, 고른 세션에 session.sendPrompt로 보낸다', async () => {
    const sub = {
      sessionId: 'sub1', model: 'codex', modelSessionId: null, createdAt: 'x', closedAt: null,
      running: true, activity: 'idle', cwd: '/repo', viewers: 0, title: 'Sub 1', parentSessionId: 'main',
    };
    const { core, posted, send } = mount({
      'session.list': () => [sub] as never,
      'session.sendPrompt': () => ({}),
      'viewer.resolve': () => ({ file: '/repo/docs/a.html' }),
    });
    send({ t: 'origin', origin });
    await tick();
    send({ t: 'pickSession' });
    await tick();
    const list = posted.filter((m) => m.t === 'sessions').at(-1)?.list as Array<{ sessionId: string; name: string }>;
    assert.deepEqual(list, [{ sessionId: 'sub1', name: 'Sub 1', model: 'codex' }]);
    send({ t: 'pageReady', url: '/docs/a.html', nav: 1 });
    await tick();
    send({ t: 'send', req: 7, sessionId: 'sub1', note: '고쳐 줘', nav: 1, el: EL(7) });
    await tick();
    assert.deepEqual(core.calls.find((c) => c.method === 'session.sendPrompt')?.params, {
      sessionId: 'sub1', text: 'docs/a.html|7|고쳐 줘',
    });
    assert.deepEqual(posted.filter((m) => m.t === 'sent').at(-1), { t: 'sent', req: 7, ok: true });
  });

  it('선택창이 열려 있는 동안 sessions.changed로 후보를 다시 센다', async () => {
    let running = true;
    const item = () => ({
      sessionId: 's', model: 'claude', modelSessionId: null, createdAt: 'x', closedAt: null,
      running, activity: 'idle', cwd: '/repo', viewers: 1,
    });
    const { core, posted, send } = mount({ 'session.list': () => [item()] as never });
    send({ t: 'origin', origin });
    await tick();
    send({ t: 'pickSession' });
    await tick();
    assert.equal((posted.filter((m) => m.t === 'sessions').at(-1)?.list as unknown[]).length, 1);
    running = false;
    core.emit('sessions.changed', { workspaceId: 'w1' });
    await tick();
    assert.equal((posted.filter((m) => m.t === 'sessions').at(-1)?.list as unknown[]).length, 0);
  });

  // ── 이동 번호: 확인이 끝난 페이지에서만 보낸다 ──
  const sub1 = {
    sessionId: 'sub1', model: 'codex', modelSessionId: null, createdAt: 'x', closedAt: null,
    running: true, activity: 'idle', cwd: '/repo', viewers: 0, title: 'Sub 1',
  };

  it('viewer.resolve 확인이 끝나기 전에 보내면 직전 페이지 경로로 가지 않고 거절한다', async () => {
    let release: (f: { file: string }) => void = () => undefined;
    const { core, posted, send } = mount({
      'session.list': () => [sub1] as never,
      'session.sendPrompt': () => ({}),
      'viewer.resolve': () => new Promise((r) => { release = r; }),
    });
    send({ t: 'origin', origin });
    await tick();
    send({ t: 'pickSession' });
    await tick();
    send({ t: 'pageReady', url: '/docs/b.html', nav: 1 });
    await tick();
    send({ t: 'send', sessionId: 'sub1', note: 'x', nav: 1, el: EL(3) });
    await tick();
    assert.equal(core.calls.some((c) => c.method === 'session.sendPrompt'), false);
    assert.equal(posted.filter((m) => m.t === 'sent').at(-1)?.ok, false);
    release({ file: '/repo/docs/b.html' });
    await tick();
    assert.deepEqual(posted.filter((m) => m.t === 'pageConfirmed').at(-1), { t: 'pageConfirmed', nav: 1, ok: true });
    send({ t: 'send', sessionId: 'sub1', note: 'x', nav: 1, el: EL(3) });
    await tick();
    assert.equal(core.calls.find((c) => c.method === 'session.sendPrompt')?.params !== undefined, true);
    assert.match((core.calls.find((c) => c.method === 'session.sendPrompt')?.params as { text: string }).text, /^docs\/b\.html\|3\|/);
  });

  it('빠른 연속 이동에서 늦게 온 옛 확인 답이 제목과 확인 상태를 덮지 않는다', async () => {
    const waiting: Array<(f: { file: string }) => void> = [];
    const { panel, posted, send } = mount({
      'viewer.resolve': () => new Promise((r) => { waiting.push(r); }),
    });
    send({ t: 'origin', origin });
    await tick();
    send({ t: 'pageReady', url: '/docs/one.html', nav: 1 });
    await tick();
    send({ t: 'pageReady', url: '/docs/two.html', nav: 2 });
    await tick();
    waiting[1]({ file: '/repo/docs/two.html' });
    await tick();
    waiting[0]({ file: '/repo/docs/one.html' });
    await tick();
    assert.equal(panel.title, 'two.html');
    assert.deepEqual(posted.filter((m) => m.t === 'pageConfirmed').map((m) => m.nav), [2]);
  });

  it('확인에 실패한 페이지는 확인 실패로 알려 보내기를 열지 않는다', async () => {
    const { core, posted, send } = mount({
      'session.list': () => [sub1] as never,
      'session.sendPrompt': () => ({}),
      'viewer.resolve': () => { throw new Error('not-found'); },
    });
    send({ t: 'origin', origin });
    await tick();
    send({ t: 'pickSession' });
    await tick();
    send({ t: 'pageReady', url: '/secret.html', nav: 1 });
    await tick();
    assert.deepEqual(posted.filter((m) => m.t === 'pageConfirmed').at(-1), { t: 'pageConfirmed', nav: 1, ok: false });
    send({ t: 'send', sessionId: 'sub1', note: '', nav: 1, el: EL(1) });
    await tick();
    assert.equal(core.calls.some((c) => c.method === 'session.sendPrompt'), false);
  });

  it('웹뷰가 넘긴 요소가 형태에 맞지 않으면 보내지 않는다', async () => {
    const { core, send } = mount({
      'session.list': () => [sub1] as never,
      'session.sendPrompt': () => ({}),
      'viewer.resolve': () => ({ file: '/repo/docs/a.html' }),
    });
    send({ t: 'origin', origin });
    await tick();
    send({ t: 'pickSession' });
    send({ t: 'pageReady', url: '/docs/a.html', nav: 1 });
    await tick();
    send({ t: 'send', sessionId: 'sub1', note: '', nav: 1, el: { line: 'x', selector: 3 } });
    send({ t: 'send', sessionId: 'sub1', note: '', nav: 1, el: null });
    await tick();
    assert.equal(core.calls.some((c) => c.method === 'session.sendPrompt'), false);
  });

  it('선택창을 닫았다 다시 연 뒤 지난 회차의 늦은 조회 결과는 적용도 구독도 하지 않는다', async () => {
    const waiting: Array<(v: unknown[]) => void> = [];
    const item = (id: string) => ({ ...sub1, sessionId: id, title: id });
    const { core, posted, send } = mount({
      'session.list': () => new Promise((r) => { waiting.push(r as never); }) as never,
    });
    send({ t: 'origin', origin });
    await tick();
    send({ t: 'pickSession' });
    await tick();
    send({ t: 'pickerClosed' });
    send({ t: 'pickSession' });
    await tick();
    waiting[1]([item('second')]);
    await tick();
    waiting[0]([item('first')]);
    await tick();
    const lists = posted.filter((m) => m.t === 'sessions').map((m) => (m.list as Array<{ sessionId: string }>).map((x) => x.sessionId));
    assert.deepEqual(lists, [['second']]);
    const before = core.calls.filter((c) => c.method === 'session.list').length;
    core.emit('sessions.changed', { workspaceId: 'w1' });
    await tick();
    assert.equal(core.calls.filter((c) => c.method === 'session.list').length - before, 1, '구독은 하나뿐이다');
  });

  it('구독으로 시작한 후보 조회도 선택창 회차를 따라, 닫고 다시 연 뒤 온 옛 답이 새 후보를 덮지 않는다', async () => {
    const item = (id: string) => ({ ...sub1, sessionId: id, title: id });
    const waiting: Array<(v: unknown[]) => void> = [];
    let mode: 'fast' | 'slow' = 'fast';
    const { core, posted, send } = mount({
      'session.list': () => (mode === 'fast' ? [item(waiting.length ? 'second' : 'first')] : new Promise((r) => { waiting.push(r as never); })) as never,
    });
    send({ t: 'origin', origin });
    await tick();
    send({ t: 'pickSession' });
    await tick();
    mode = 'slow';
    core.emit('sessions.changed', { workspaceId: 'w1' }); // 첫 회차 구독이 늦은 조회를 시작한다
    await tick();
    send({ t: 'pickerClosed' });
    mode = 'fast';
    send({ t: 'pickSession' });
    await tick();
    waiting[0]([item('stale')]);
    await tick();
    const last = posted.filter((m) => m.t === 'sessions').at(-1)?.list as Array<{ sessionId: string }>;
    assert.equal(last.some((x) => x.sessionId === 'stale'), false);
  });

  // ── 구독 수명 ──
  it('후보 조회를 기다리는 사이 선택창이 닫히면 sessions.changed 구독을 걸지 않는다', async () => {
    let release: (v: never[]) => void = () => undefined;
    let first = true;
    const { core, send } = mount({
      'session.list': () => (first ? new Promise((r) => { first = false; release = r as never; }) : []) as never,
    });
    send({ t: 'origin', origin });
    await tick();
    send({ t: 'pickSession' });
    await tick();
    send({ t: 'pickerClosed' });
    release([]);
    await tick();
    const before = core.calls.filter((c) => c.method === 'session.list').length;
    core.emit('sessions.changed', { workspaceId: 'w1' });
    await tick();
    assert.equal(core.calls.filter((c) => c.method === 'session.list').length, before);
  });

  it('다시 시도(재연결)로 웹뷰가 바뀌면 옛 선택창의 후보 구독이 남지 않는다', async () => {
    const { core, send } = mount({ 'session.list': () => [] as never });
    send({ t: 'origin', origin });
    await tick();
    send({ t: 'pickSession' });
    await tick();
    core.connect({ reconnect: true });
    await tick();
    const before = core.calls.filter((c) => c.method === 'session.list').length;
    core.emit('sessions.changed', { workspaceId: 'w1' });
    await tick();
    assert.equal(core.calls.filter((c) => c.method === 'session.list').length, before);
  });

  it('짚은 요소·좌표는 형태를 검사한 것만 받고, 이동 번호가 맞는 확인만 받는다', () => {
    const body = scriptBody(build(51234));
    assert.match(body, /if \(!isEl\(d\.el\) \|\| !isRect\(d\.rect\)\) return;/);
    assert.match(body, /if \(d\.nav !== navSeq\) return;/);
    assert.match(body, /nav: navSeq/);
  });
});

describe('views/viewerPanel — isPickedElement', () => {
  it('요소 정보의 모양이 맞을 때만 참이다', () => {
    assert.equal(isPickedElement({ line: 1, lineIsAncestor: false, selector: 'a', tag: 'a', text: '' }), true);
    assert.equal(isPickedElement({ line: 1.5, lineIsAncestor: false, selector: 'a', tag: 'a', text: '' }), false);
    assert.equal(isPickedElement({ line: -1, lineIsAncestor: false, selector: 'a', tag: 'a', text: '' }), false);
    assert.equal(isPickedElement({ line: 1, lineIsAncestor: 'no', selector: 'a', tag: 'a', text: '' }), false);
    assert.equal(isPickedElement(null), false);
    assert.equal(isPickedElement('x'), false);
  });
});

// ── 렌더된 웹뷰 스크립트의 메시지 처리기를 실제로 돌린다 ──
describe('views/viewerPanel — 웹뷰 메시지 경계(실행)', () => {
  const SERVER = 'http://127.0.0.1:51234';
  const SELF = 'vscode-webview://abc';
  const boot = () => runWebviewScript(scriptBody(buildViewerHtml(ASSETS, CSP, 51234, SERVER + '/docs/a.html')), SELF);
  const state = (detail: string) => ({ t: 'state', state: 'serverError', detail });

  it('웹뷰 자기 출처에서 온 익스텐션 메시지는 받는다 — 부모 창이 자기 자신이어도 발신 창으로 가르지 않는다', () => {
    const h = boot();
    h.dispatch({ source: {}, origin: SELF, data: state('받음') });
    assert.equal(h.sets['msg.textContent'], '받음');
  });

  it('서버 출처의 메시지는 익스텐션 메시지로 받지 않는다', () => {
    const h = boot();
    h.dispatch({ source: {}, origin: SERVER, data: state('가짜') });
    assert.equal(h.sets['msg.textContent'], undefined);
  });

  it('우리 iframe 창이 보낸 익스텐션 형식 메시지는 받지 않는다', () => {
    const h = boot();
    h.dispatch({ source: h.frameWin, origin: SELF, data: state('가짜') });
    h.dispatch({ source: h.frameWin, origin: SERVER, data: state('가짜') });
    assert.equal(h.sets['msg.textContent'], undefined);
  });

  it('iframe 메시지는 서버 출처에서 온 것만 받고(ready → pageReady), 다른 출처는 거른다', () => {
    const h = boot();
    h.dispatch({ source: h.frameWin, origin: 'https://evil.example', data: { ab: 'ready', url: '/x.html' } });
    assert.equal(h.posted.length, 0);
    h.dispatch({ source: h.frameWin, origin: SERVER, data: { ab: 'ready', url: '/x.html' } });
    assert.deepEqual(h.posted.map((m) => m.t), ['pageReady']);
    assert.equal(h.posted[0].url, '/x.html');
  });

  // 잡는 결함: 짚기 스크립트가 서버 밖으로 가는 링크를 막았는데(데스크톱과 같은 번들) 익스텐션 뷰어가 이를 호스트에 알리지 않아 눌러도 안내 없이 아무 일이 없다.
  it('iframe이 알린 막힌 이동을 호스트에 넘기고, 다른 출처의 같은 메시지는 거른다', () => {
    const h = boot();
    h.dispatch({ source: h.frameWin, origin: 'https://evil.example', data: { ab: 'blocked', url: 'http://x.example/' } });
    assert.equal(h.posted.length, 0);
    h.dispatch({ source: h.frameWin, origin: SERVER, data: { ab: 'blocked', url: 'http://127.0.0.1:9999/x' } });
    assert.deepEqual(h.posted, [{ t: 'blocked', url: 'http://127.0.0.1:9999/x' }]);
  });

  it('시작 단계의 ack·state도 웹뷰 자기 출처에서 온 것만 받는다', () => {
    const h = runWebviewScript(scriptBody(buildViewerHtml(ASSETS, CSP)), SELF);
    h.dispatch({ source: {}, origin: 'https://evil.example', data: state('가짜') });
    assert.equal(h.sets['msg.textContent'], undefined);
    h.dispatch({ source: {}, origin: SELF, data: state('받음') });
    assert.equal(h.sets['msg.textContent'], '받음');
  });

  const EL = { line: 4, lineIsAncestor: false, selector: 'p', tag: 'p', text: 't' };
  const RECT = { x: 1, y: 1, w: 1, h: 1 };
  const fromFrame = (h: ReturnType<typeof boot>, data: Record<string, unknown>) =>
    h.dispatch({ source: h.frameWin, origin: SERVER, data });
  const fromExt = (h: ReturnType<typeof boot>, data: Record<string, unknown>) =>
    h.dispatch({ source: {}, origin: SELF, data });
  /** 페이지가 뜨고 호스트가 확인했으며, 세션을 골라 에이전트 모드가 켜진 상태(spec/02 5.2절의 선택 가능 조건). */
  function agentBoot() {
    const h = boot();
    fromFrame(h, { ab: 'ready', url: '/docs/a.html' });
    fromExt(h, { t: 'pageConfirmed', nav: 1, ok: true });
    fromExt(h, { t: 'sessions', list: [{ sessionId: 's1', model: 'claude', name: 'n' }] });
    h.fire('div', 'click'); // 선택창의 첫 줄(모달 쪽) — 세션을 고르고 에이전트 모드로 들어간다
    assert.ok(h.posted.some((m) => m.t === 'mode' && m.on === true), '에이전트 모드로 들어가지 못했다');
    return h;
  }

  it('읽기 모드에서는 페이지가 보내는 요소 선택(pick·rect)을 받지 않는다', () => {
    const h = boot();
    fromFrame(h, { ab: 'ready', url: '/docs/a.html' });
    fromExt(h, { t: 'pageConfirmed', nav: 1, ok: true }); // 확인은 됐지만 읽기 모드
    fromFrame(h, { ab: 'pick', el: EL, rect: RECT });
    assert.equal(h.sets['brief.textContent'], undefined);
    assert.notEqual(h.sets['panel.hidden'], false);
  });

  it('에이전트 모드여도 페이지가 확인되기 전(이동 직후)에는 요소 선택을 받지 않는다', () => {
    const h = agentBoot();
    fromFrame(h, { ab: 'ready', url: '/docs/b.html' }); // 새 페이지 — 확인 전
    fromFrame(h, { ab: 'pick', el: EL, rect: RECT });
    assert.equal(h.sets['panel.hidden'], true);
    fromExt(h, { t: 'pageConfirmed', nav: 2, ok: true });
    fromFrame(h, { ab: 'pick', el: EL, rect: RECT });
    assert.equal(h.sets['panel.hidden'], false);
  });

  it('보내기 닫힘 — 페이지 이동이 시작되면(leave) 열려 있던 요소 패널을 닫는다', () => {
    const h = agentBoot();
    fromFrame(h, { ab: 'pick', el: EL, rect: RECT });
    assert.equal(h.sets['panel.hidden'], false);
    fromFrame(h, { ab: 'leave', y: 0 });
    assert.equal(h.sets['panel.hidden'], true);
  });

  it('새 페이지가 뜨면(ready) 옛 페이지에서 열려 있던 요소 패널을 닫는다', () => {
    const h = agentBoot();
    fromFrame(h, { ab: 'pick', el: EL, rect: RECT });
    assert.equal(h.sets['panel.hidden'], false);
    fromFrame(h, { ab: 'ready', url: '/docs/b.html' });
    assert.equal(h.sets['panel.hidden'], true);
  });

  it('지금 패널이 보낸 요청이 아닌 sent 답(옛 요청의 성공 답)은 새 요소 패널을 닫지 않는다', () => {
    const h = agentBoot();
    fromFrame(h, { ab: 'pick', el: EL, rect: RECT });
    assert.equal(h.sets['panel.hidden'], false);
    fromExt(h, { t: 'sent', req: 1, ok: true });
    fromExt(h, { t: 'sent', ok: true });
    assert.equal(h.sets['panel.hidden'], false, '요청 번호가 안 맞는 답은 무시한다');
  });

  it('같은 페이지에서 보낸 뒤 답이 오기 전에 다른 요소를 다시 짚으면, 늦게 온 앞 요소의 답이 새 패널을 닫지 않는다', () => {
    const h = agentBoot();
    fromFrame(h, { ab: 'pick', el: EL, rect: RECT });
    h.fire('send', 'click');
    const req = h.posted.find((m) => m.t === 'send')?.req;
    assert.equal(typeof req, 'number');
    fromFrame(h, { ab: 'pick', el: { ...EL, line: 9 }, rect: RECT }); // 답 전에 새 요소
    assert.equal(h.sets['send.disabled'], false, '새 요소는 앞 요소의 답을 기다리며 잠기지 않는다');
    fromExt(h, { t: 'sent', req, ok: true });
    assert.equal(h.sets['panel.hidden'], false);
  });

  it('짚은 요소가 형태에 맞지 않으면 패널을 열지 않는다', () => {
    const h = agentBoot();
    fromFrame(h, { ab: 'pick', el: { line: 'x' }, rect: RECT });
    assert.equal(h.sets['brief.textContent'], undefined);
    fromFrame(h, { ab: 'pick', el: EL, rect: RECT });
    assert.match(String(h.sets['brief.textContent']), /4$/);
  });
});
