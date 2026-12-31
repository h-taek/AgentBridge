// 보드 뷰 — board.get으로 받은 판을 웹뷰에 보내고(board.changed가 오면 다시 받음), 카드 누르기는 board.open으로 core에 묻는다.
import { strict as assert } from 'assert';
import { resolve } from 'path';
import * as vscode from 'vscode';
import type { Board } from '@ergane/ui/protocol';
import { BoardViewProvider } from '../src/views/boardView';
import { fakeCore } from './fakeCoreApi';

const board = (title: string): Board => ({
  groups: [{
    workspaceId: 'w1', title: 'repo', workspacePath: '/repo', open: true,
    cards: [{ sessionId: 'a', harness: 'claude', title, running: true, activity: 'idle', lastActivityAt: new Date().toISOString(), hidden: false }],
  }],
});

function makeView() {
  const posted: Array<{ type: string; windows?: Array<{ cards: Array<{ name: string }> }> }> = [];
  let onMessage: (m: unknown) => void = () => undefined;
  const view = {
    visible: true,
    webview: {
      options: {}, html: '', cspSource: 'csp',
      asWebviewUri: () => ({ toString: () => 'x' }),
      onDidReceiveMessage: (cb: (m: unknown) => void) => { onMessage = cb; return { dispose() {} }; },
      postMessage: (m: never) => { posted.push(m); return Promise.resolve(true); },
    },
    onDidChangeVisibility: () => ({ dispose() {} }),
    onDidDispose: () => ({ dispose() {} }),
  };
  return { view: view as unknown as vscode.WebviewView, posted, send: (m: unknown) => onMessage(m) };
}

const tick = (): Promise<void> => new Promise((r) => setImmediate(r));
const assets = { fsPath: '/ext', toString: () => 'file:///ext' } as unknown as vscode.Uri;

describe('BoardViewProvider', () => {
  let opened: unknown[][];
  const exec = vscode.commands as unknown as { executeCommand: (...a: unknown[]) => Promise<unknown> };
  const real = exec.executeCommand;
  beforeEach(() => {
    opened = [];
    exec.executeCommand = async (...a) => { opened.push(a); return undefined; };
  });
  afterEach(() => { exec.executeCommand = real; });

  it('board.changed 이벤트를 받으면 판을 다시 받아 웹뷰에 보낸다(폴링 없음)', async () => {
    let title = 'first';
    const core = fakeCore({ 'board.get': () => board(title) });
    const p = new BoardViewProvider(assets, core.api);
    p.subscribe();
    const { view, posted } = makeView();
    p.resolveWebviewView(view);
    await tick();
    assert.equal(posted.at(-1)?.windows?.[0].cards[0].name, 'first');
    title = 'second';
    core.emit('board.changed');
    await tick();
    assert.equal(posted.at(-1)?.windows?.[0].cards[0].name, 'second');
  });

  it('다시 붙으면 판을 새로 받는다', async () => {
    let title = 'before';
    const core = fakeCore({ 'board.get': () => board(title) });
    const p = new BoardViewProvider(assets, core.api);
    p.subscribe();
    const { view, posted } = makeView();
    p.resolveWebviewView(view);
    await tick();
    title = 'after';
    core.connect({ reconnect: true });
    await tick();
    assert.equal(posted.at(-1)?.windows?.[0].cards[0].name, 'after');
  });

  it('카드를 누르면 board.open을 부르고, 열 창이 없다고 답하면 그 폴더를 새 창으로 연다', async () => {
    const core = fakeCore({
      'board.get': () => board('x'),
      'board.open': () => ({ needsWindow: '/other/repo' }),
    });
    const p = new BoardViewProvider(assets, core.api);
    const { view, send } = makeView();
    p.resolveWebviewView(view);
    await tick();
    send({ type: 'open', workspaceId: 'w1', sessionId: 'a' });
    await tick();
    assert.deepEqual(core.calls.filter((c) => c.method === 'board.open').map((c) => c.params), [{ sessionId: 'a' }]);
    assert.equal(opened[0][0], 'vscode.openFolder');
    assert.deepEqual(opened[0][2], { forceNewWindow: true });
  });

  it('창이 열려 있으면(needsWindow 없음) 폴더를 열지 않는다', async () => {
    const core = fakeCore({ 'board.get': () => board('x'), 'board.open': () => ({ revealedIn: 'h1' }) });
    const p = new BoardViewProvider(assets, core.api);
    const { view, send } = makeView();
    p.resolveWebviewView(view);
    await tick();
    send({ type: 'open', workspaceId: 'w1', sessionId: 'a' });
    await tick();
    assert.equal(opened.length, 0);
  });

  it('지금 판에 없는 카드는 아무것도 하지 않는다', async () => {
    const core = fakeCore({ 'board.get': () => board('x') });
    const p = new BoardViewProvider(assets, core.api);
    const { view, send } = makeView();
    p.resolveWebviewView(view);
    await tick();
    send({ type: 'open', workspaceId: 'w1', sessionId: 'nope' });
    await tick();
    assert.equal(core.calls.some((c) => c.method === 'board.open'), false);
  });

  it('숨기기·이름 바꾸기는 core 요청으로 간다', async () => {
    const core = fakeCore({
      'board.get': () => board('x'), 'board.setHidden': () => ({}), 'session.rename': () => ({}), 'workspace.rename': () => ({}),
    });
    const p = new BoardViewProvider(assets, core.api);
    const { view, send } = makeView();
    p.resolveWebviewView(view);
    await tick();
    send({ type: 'hide', hidden: true, cards: [{ workspaceId: 'w1', sessionId: 'a' }] });
    send({ type: 'renameSession', workspaceId: 'w1', sessionId: 'a', name: ' 새 이름 ' });
    send({ type: 'renameWorkspace', workspaceId: 'w1', name: 'proj' });
    await tick();
    const by = (m: string) => core.calls.find((c) => c.method === m)?.params;
    assert.deepEqual(by('board.setHidden'), { sessionIds: ['a'], hidden: true });
    assert.deepEqual(by('session.rename'), { sessionId: 'a', title: '새 이름' });
    assert.deepEqual(by('workspace.rename'), { workspaceId: 'w1', title: 'proj' });
  });
});

describe('BoardViewProvider — 웹뷰 페이지', () => {
  // 그리기 코드는 packages/ui의 공용 보드가 맡고 CSS도 그쪽 파일(board.css → out/boardWebview.css)이다. 페이지가 그 CSS를
  // 싣지 않으면 카드가 모양 없이 한 자리에 쌓인다.
  it('보드 스크립트와 그 CSS를 함께 싣는다', () => {
    const p = new BoardViewProvider(assets, fakeCore({}).api);
    const asked: string[] = [];
    const view = {
      visible: false,
      webview: {
        options: {}, html: '', cspSource: 'csp',
        asWebviewUri: (u: { fsPath: string }) => { asked.push(u.fsPath); return { toString: () => u.fsPath }; },
        onDidReceiveMessage: () => ({ dispose() {} }),
        postMessage: () => Promise.resolve(true),
      },
      onDidChangeVisibility: () => ({ dispose() {} }),
      onDidDispose: () => ({ dispose() {} }),
    };
    p.resolveWebviewView(view as never);
    assert.deepEqual(asked.sort(), ['/ext/out/boardWebview.css', '/ext/out/boardWebview.js']);
    assert.match(view.webview.html, /<link rel="stylesheet" href="\/ext\/out\/boardWebview\.css">/);
  });
});

describe('BoardViewProvider — 시간 표시', () => {
  it("받아 둔 판의 '몇 분 전'을 core를 다시 부르지 않고 주기마다 새로 센다", async () => {
    const realNow = Date.now;
    let now = Date.parse('2026-09-08T12:00:00Z');
    Date.now = () => now;
    try {
      const core = fakeCore({
        'board.get': () => ({
          groups: [{
            workspaceId: 'w1', title: 'repo', workspacePath: '/repo', open: true,
            cards: [{ sessionId: 'a', harness: 'claude', title: 't', running: true, activity: 'idle', lastActivityAt: '2026-09-08T11:58:00Z', hidden: false }],
          }],
        }),
      });
      const p = new BoardViewProvider(assets, core.api, 5);
      const posted: Array<{ type: string; windows?: Array<{ cards: Array<{ timeAgo: string }> }> }> = [];
      p.resolveWebviewView({
        visible: true,
        webview: {
          options: {}, html: '', cspSource: 'csp', asWebviewUri: () => ({ toString: () => 'x' }),
          onDidReceiveMessage: () => ({ dispose() {} }),
          postMessage: (m: never) => { posted.push(m); return Promise.resolve(true); },
        },
        onDidChangeVisibility: () => ({ dispose() {} }),
        onDidDispose: () => ({ dispose() {} }),
      } as never);
      await tick();
      assert.equal(posted.at(-1)?.windows?.[0].cards[0].timeAgo, '2 min ago');
      now += 3 * 60_000;
      await new Promise((r) => setTimeout(r, 30));
      assert.equal(posted.at(-1)?.windows?.[0].cards[0].timeAgo, '5 min ago');
      assert.equal(core.calls.filter((c) => c.method === 'board.get').length, 1);
    } finally {
      Date.now = realNow;
    }
  });
});

describe('보드 웹뷰 스크립트', () => {
  // 웹뷰가 싣는 out/boardWebview.js는 packages/ui의 board/webview.ts를 esbuild가 묶은 것이다. 번들이 깨지거나(해소 안 되는
  // import) 내놓은 글이 문법 오류면 보드가 빈 화면이 되는데, 어느 쪽도 tsc·mocha가 보지 않는다. 같은 입력을
  // 메모리에서 묶어 파서에 태운다(new Function은 파싱만 한다).
  it('묶인 스크립트가 문법 오류 없이 파싱된다', () => {
    // eslint-disable-next-line @typescript-eslint/no-require-imports
    const { buildSync } = require('esbuild') as typeof import('esbuild');
    const out = buildSync({
      entryPoints: [resolve(__dirname, '../../../packages/ui/src/board/webview.ts')],
      bundle: true, write: false, outdir: 'out', platform: 'browser', format: 'iife', target: 'es2022', logLevel: 'silent',
    });
    const js = out.outputFiles.filter((f) => f.path.endsWith('.js'));
    assert.equal(js.length, 1);
    assert.doesNotThrow(() => new Function(js[0].text));
  });
});
