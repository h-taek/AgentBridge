// 세션 탭이 core와 주고받는 상태(spec/03 7.3·7.4·13.1절).
//
// 탭은 snapshot을 그린 뒤 seq가 그보다 큰 출력만 이어 그린다. 이 판정이 틀리면 같은 글이 두 번 찍히거나,
// 다시 붙은 뒤 화면이 멈춘다. 닫기는 확인 창과 detach의 순서가 틀리면 사용자가 고른 것과 반대로 세션이 끝나거나 남는다.
import { strict as assert } from 'assert';
import * as vscode from 'vscode';
import type { ConnectedInfo } from '../src/core/coreClient';
import { CoreRequestError } from '../src/core/coreClient';
import type { CoreApi } from '../src/core/coreApi';
import {
  ChatPanel,
  SessionTab,
  TabHub,
  parseRestoreState,
  registerSessionTabs,
  type TabView,
  type ToWebview,
} from '../src/views/chatPanel';

type Handler = (params: unknown) => void;

interface Call {
  method: string;
  params: Record<string, unknown>;
}

/** CoreApi를 구현한 평면 객체. 답은 `replies`로 정하고, 부른 요청은 `calls`에 쌓인다. */
function fakeCore() {
  const handlers = new Map<string, Set<Handler>>();
  const connected = new Set<(info: ConnectedInfo) => void>();
  const calls: Call[] = [];
  const replies: Record<string, (params: Record<string, unknown>) => unknown> = {};
  const workspace = { path: '/ws', workspaceId: 'w1' };

  const reply = (method: string, params: unknown): Promise<unknown> => {
    calls.push({ method, params: params as Record<string, unknown> });
    const r = replies[method];
    return Promise.resolve().then(() => (r ? r(params as Record<string, unknown>) : {}));
  };
  const req = (method: string) => (params: unknown) => reply(method, params) as Promise<never>;
  const withSnapshot =
    (method: string) =>
    (params: unknown, opts?: { onSnapshot?: (r: never) => void }) =>
      reply(method, params).then((r) => {
        opts?.onSnapshot?.(r as never);
        return r as never;
      });
  const unused = () => Promise.reject(new Error('시험에서 쓰지 않는다'));

  const api: CoreApi = {
    workspace: () => workspace,
    onConnected: (h) => {
      connected.add(h);
      return { dispose: () => connected.delete(h) };
    },
    on: ((method: string, h: Handler) => {
      let set = handlers.get(method);
      if (!set) handlers.set(method, (set = new Set()));
      set.add(h);
      return { dispose: () => set!.delete(h) };
    }) as CoreApi['on'],
    host: { focus: unused },
    session: {
      create: withSnapshot('session.create'),
      open: withSnapshot('session.open'),
      detach: req('session.detach'),
      input: req('session.input'),
      resize: req('session.resize'),
      focus: req('session.focus'),
      sendPrompt: req('session.sendPrompt'),
      closePlan: req('session.closePlan'),
      rename: unused,
      delete: unused,
      list: req('session.list'),
    },
    attachment: { save: unused },
    board: { get: unused, open: unused, setHidden: unused, renameWorkspace: unused },
    context: { get: unused, refine: unused, reset: unused },
    memory: { list: unused, read: unused, setPinned: unused, paths: unused },
    usage: { get: unused, refresh: unused },
    models: { table: unused, set: unused },
    settings: { get: unused, set: unused, migrate: unused, schema: unused },
    install: { status: unused, repair: unused },
    viewer: { open: unused, close: unused, resolve: unused },
    search: { query: unused },
    monitor: { list: unused },
    notice: { action: unused },
  };

  return {
    api,
    calls,
    replies,
    emit(method: string, params: unknown) {
      for (const h of handlers.get(method) ?? []) h(params);
    },
    connect(reconnect: boolean) {
      for (const h of connected) h({ hostId: 'h', coreVersion: '0', workspaces: [workspace], reconnect });
    },
    sent: (method: string) => calls.filter((c) => c.method === method),
  };
}

function fakeView() {
  const posted: ToWebview[] = [];
  const titles: string[] = [];
  let closed = 0;
  const view: TabView = {
    post: (m) => posted.push(m),
    setTitle: (t) => titles.push(t),
    close: () => {
      closed += 1;
    },
  };
  return {
    view,
    posted,
    titles,
    closed: () => closed,
    drawnOutputs: () => posted.filter((m) => m.type === 'output').map((m) => (m as { data: string }).data),
  };
}

const flush = () => new Promise((r) => setImmediate(r));
const snap = (seq: number) => ({ snapshot: { seq, dataBase64: `snap${seq}` }, cols: 80, rows: 24, running: true });
const out = (sessionId: string, seq: number) => ({ sessionId, seq, dataBase64: `out${seq}` });

/** core에 붙어 snapshot을 그린 탭. */
async function openTab(core: ReturnType<typeof fakeCore>, hub: TabHub, snapshotSeq: number) {
  const v = fakeView();
  const tab = new SessionTab(hub, { sessionId: 's1', harness: 'claude', title: 'Claude' });
  hub.add(tab);
  tab.fit = { cols: 100, rows: 30 };
  tab.attachView(v.view);
  core.replies['session.open'] = () => snap(snapshotSeq);
  await tab.open();
  return { tab, v };
}

const noHandlers = { reveal: () => undefined, openTab: () => undefined, listed: () => undefined };

describe('chatPanel', () => {
  describe('snapshot 뒤 출력 이어 그리기', () => {
    it('seq가 snapshot 이하인 출력과 같은 seq를 다시 받은 출력은 버리고, 큰 것만 차례로 그린다', async () => {
      const core = fakeCore();
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { v } = await openTab(core, hub, 5);

      for (const seq of [4, 5, 6, 6, 7]) core.emit('session.output', out('s1', seq));

      assert.deepEqual(v.posted[0], { type: 'snapshot', cols: 80, rows: 24, seq: 5, data: 'snap5' });
      assert.deepEqual(v.drawnOutputs(), ['out6', 'out7']);
    });

    it('resync를 받으면 지금 창 크기로 다시 열고 새 snapshot부터 이어 그린다', async () => {
      const core = fakeCore();
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { v } = await openTab(core, hub, 5);
      core.emit('session.output', out('s1', 6));

      core.replies['session.open'] = () => snap(20);
      core.emit('session.resync', { sessionId: 's1' });
      await flush();
      core.emit('session.output', out('s1', 19));
      core.emit('session.output', out('s1', 21));

      const opens = core.sent('session.open');
      assert.equal(opens.length, 2);
      assert.deepEqual(opens[1].params, { sessionId: 's1', cols: 100, rows: 30 });
      assert.deepEqual(v.posted.filter((m) => m.type === 'snapshot').map((m) => (m as { seq: number }).seq), [5, 20]);
      assert.deepEqual(v.drawnOutputs(), ['out6', 'out21']);
    });

    it('다시 붙으면 열린 탭을 다시 연다 — 이어 열린 새 프로세스의 seq는 1부터라 그것도 그린다', async () => {
      const core = fakeCore();
      core.replies['session.list'] = () => [];
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { v } = await openTab(core, hub, 40);

      core.replies['session.open'] = () => snap(0);
      core.connect(true);
      await flush();
      core.emit('session.output', out('s1', 1));

      assert.equal(core.sent('session.open').length, 2);
      assert.deepEqual(v.drawnOutputs(), ['out1']);
    });

    it('처음 붙을 때는 다시 열지 않는다', async () => {
      const core = fakeCore();
      core.replies['session.list'] = () => [];
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      await openTab(core, hub, 1);

      core.connect(false);
      await flush();

      assert.equal(core.sent('session.open').length, 1);
    });
  });

  describe('닫기', () => {
    const ctx = (answer: boolean) => ({ shuttingDown: false, askDisabled: false, ask: async () => answer });

    it('진행 중인 세션에서 취소를 고르면 떼지 않고 탭을 남긴다', async () => {
      const core = fakeCore();
      const hub = new TabHub(core.api);
      const { tab } = await openTab(core, hub, 1);
      core.replies['session.closePlan'] = () => ({ working: true, otherViewers: 0 });

      assert.equal(await tab.requestClose(ctx(false)), 'kept');
      assert.equal(core.sent('session.detach').length, 0);
      assert.equal(hub.get('s1'), tab);
    });

    it('닫기를 고르면 세션에서 떼고 더는 이벤트를 받지 않는다', async () => {
      const core = fakeCore();
      const hub = new TabHub(core.api);
      const { tab } = await openTab(core, hub, 1);
      core.replies['session.closePlan'] = () => ({ working: true, otherViewers: 0 });

      assert.equal(await tab.requestClose(ctx(true)), 'closed');
      assert.deepEqual(core.sent('session.detach').map((c) => c.params), [{ sessionId: 's1' }]);
      assert.equal(hub.get('s1'), undefined);
    });

    it('확인 창이 떠 있는 사이 세션이 지워졌으면 취소해도 탭을 되살리지 않고, 뗄 것도 없다', async () => {
      const core = fakeCore();
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { tab } = await openTab(core, hub, 1);
      core.replies['session.closePlan'] = () => ({ working: true, otherViewers: 0 });

      const result = await tab.requestClose({
        ...ctx(false),
        ask: async () => {
          core.emit('session.removed', { sessionId: 's1' });
          return false;
        },
      });

      assert.equal(result, 'closed');
      assert.equal(core.sent('session.detach').length, 0);
    });

    it('지워진 세션은 확인 없이 탭을 닫고 떼지 않는다', async () => {
      const core = fakeCore();
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { tab, v } = await openTab(core, hub, 1);
      let asked = 0;

      core.emit('session.removed', { sessionId: 's1' });
      const result = await tab.requestClose({ ...ctx(false), ask: async () => (asked++, false) });

      assert.equal(v.closed(), 1);
      assert.equal(result, 'closed');
      assert.equal(asked, 0);
      assert.equal(core.sent('session.detach').length, 0);
    });

    it('새 세션의 답을 받기 전에 탭을 닫았으면 답이 오는 대로 뗀다 — 아무도 보지 않는 세션이 남지 않게', async () => {
      const core = fakeCore();
      const hub = new TabHub(core.api);
      const tab = new SessionTab(hub, { harness: 'codex', title: 'Codex' });
      tab.fit = { cols: 100, rows: 30 };
      tab.attachView(fakeView().view);
      let answer!: () => void;
      core.replies['session.create'] = () =>
        new Promise((r) => (answer = () => r({ sessionId: 's9', snapshot: { seq: 0, dataBase64: '' } })));

      const creating = tab.create('/ws');
      await flush();
      assert.equal(await tab.requestClose(ctx(false)), 'closed');
      answer();
      await creating;

      assert.deepEqual(core.sent('session.detach').map((c) => c.params), [{ sessionId: 's9' }]);
      assert.equal(hub.get('s9'), undefined);
    });
  });

  describe('창을 다시 열 때 되살리기', () => {
    it('웹뷰 상태에서 세션을 읽는다 — 0.12.0 전 상태(model·terminalName)도', () => {
      assert.deepEqual(parseRestoreState({ sessionId: 's1', harness: 'agy', title: '정리' }), {
        sessionId: 's1',
        harness: 'agy',
        title: '정리',
      });
      assert.deepEqual(
        parseRestoreState({ sessionId: 's2', model: 'codex', workspaceId: 'w', modelSessionId: null, terminalName: 'Codex' }),
        { sessionId: 's2', harness: 'codex', title: 'Codex' },
      );
      assert.equal(parseRestoreState({ sessionId: null, model: 'claude' }), null);
    });

    it('그 사이 지워진 세션이면 탭을 닫는다', async () => {
      const core = fakeCore();
      const hub = new TabHub(core.api);
      const v = fakeView();
      const tab = new SessionTab(hub, { sessionId: 'gone', harness: 'claude', title: 'Claude' });
      tab.fit = { cols: 100, rows: 30 };
      tab.attachView(v.view);
      core.replies['session.open'] = () => {
        throw new CoreRequestError('없다', 'not-found');
      };

      await tab.open();

      assert.equal(v.closed(), 1);
    });
  });

  it('입력은 UTF-8 바이트로 보낸다 — 한글이 깨지지 않게', async () => {
    const core = fakeCore();
    const { tab } = await openTab(core, new TabHub(core.api), 1);

    tab.input('한글\r');

    const sent = core.sent('session.input')[0].params;
    assert.equal(Buffer.from(sent.dataBase64 as string, 'base64').toString('utf8'), '한글\r');
  });

  it('이 창 워크스페이스의 세션 목록이 바뀌면 탭 제목을 맞춘다 — 이름이 없으면 하니스 이름', async () => {
    const core = fakeCore();
    const hub = new TabHub(core.api);
    hub.wire(noHandlers);
    const { v } = await openTab(core, hub, 1);
    const other = fakeView();
    const tab2 = new SessionTab(hub, { sessionId: 's2', harness: 'codex', title: '옛 이름' });
    tab2.attachView(other.view);
    hub.add(tab2);
    core.replies['session.list'] = () => [
      { sessionId: 's1', model: 'claude', title: '리팩터링', cwd: '/ws' },
      { sessionId: 's2', model: 'codex', cwd: '/ws' },
    ];

    core.emit('sessions.changed', { workspaceId: 'other' });
    await flush();
    assert.equal(core.sent('session.list').length, 0);

    core.emit('sessions.changed', { workspaceId: 'w1' });
    await flush();
    await flush();

    assert.deepEqual(v.titles, ['리팩터링']);
    assert.deepEqual(other.titles, ['Codex']);
  });

  describe('웹뷰 HTML', () => {
    // 웹뷰 스크립트는 템플릿 문자열 안이라 tsc도 mocha도 안 본다. 실제로 만들어진 HTML에서 뽑아 파서에 태운다.
    function html(title: string): string {
      const win = vscode.window as unknown as Record<string, unknown>;
      const ns = vscode as unknown as Record<string, unknown>;
      const saved = { serializer: win.registerWebviewPanelSerializer, theme: win.activeColorTheme };
      win.registerWebviewPanelSerializer = () => ({ dispose: () => undefined });
      win.activeColorTheme = { kind: 2 };
      ns.ColorThemeKind ??= { Light: 1, Dark: 2, HighContrast: 3, HighContrastLight: 4 };
      try {
        registerSessionTabs(
          { subscriptions: [], extensionUri: vscode.Uri.file('/ext') } as unknown as vscode.ExtensionContext,
          fakeCore().api,
        );
        const webview = { cspSource: 'vscode-webview://stub', asWebviewUri: () => ({ toString: () => 'https://webview/a' }) };
        const self = {
          panel: { webview },
          tab: { harness: 'claude', restoreState: () => ({ sessionId: 's1', harness: 'claude', title }) },
        };
        return (ChatPanel.prototype as unknown as { buildHtml(this: unknown): string }).buildHtml.call(self);
      } finally {
        win.registerWebviewPanelSerializer = saved.serializer;
        win.activeColorTheme = saved.theme;
      }
    }

    it('스크립트가 문법 오류 없이 파싱되고 채우지 못한 템플릿 자리가 없다', () => {
      const doc = html('Claude');
      const m = /<script nonce="[^"]+">([\s\S]*?)<\/script>/.exec(doc);
      assert.ok(m, '스크립트를 찾지 못했다');
      assert.doesNotThrow(() => new Function(m[1]));
      assert.equal(/\$\{/.test(doc), false);
    });

    it('세션 이름에 닫는 script 태그가 있어도 스크립트 블록을 벗어나지 못한다', () => {
      const doc = html('</script><script>alert(1)</script>');
      assert.equal(doc.split('<script nonce=').length - 1, 5); // xterm·fit·webgl·unicode11 + 본문
      assert.equal(doc.includes('alert(1)</script>'), false);
    });
  });
});
