// 세션 탭이 core와 주고받는 상태(spec/03 7.3·7.4·13.1절).
//
// 탭은 snapshot을 그린 뒤 seq가 그보다 큰 출력만 이어 그린다. 이 판정이 틀리면 같은 글이 두 번 찍히거나,
// 다시 붙은 뒤 화면이 멈춘다. 닫기는 확인 창과 detach의 순서가 틀리면 사용자가 고른 것과 반대로 세션이 끝나거나 남는다.
import { strict as assert } from 'assert';
import * as vscode from 'vscode';
import { buildSync } from 'esbuild';
import { join } from 'path';
import type { ConnectedInfo } from '../src/core/coreClient';
import { CoreRequestError } from '../src/core/coreClient';
import type { CoreApi } from '../src/core/coreApi';
import {
  ChatPanel,
  SessionTab,
  TERM_QUEUE_JS,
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
  const lost = new Set<() => void>();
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
    scratchpadPath: () => undefined,
    onConnected: (h) => {
      connected.add(h);
      return { dispose: () => connected.delete(h) };
    },
    onDisconnected: (h) => {
      lost.add(h);
      return { dispose: () => lost.delete(h) };
    },
    currentConnection: () => 1,
    on: ((method: string, h: Handler) => {
      let set = handlers.get(method);
      if (!set) handlers.set(method, (set = new Set()));
      set.add(h);
      return { dispose: () => set!.delete(h) };
    }) as CoreApi['on'],
    host: { focus: unused },
    released: req('workspace.released'),
    whatsNew: { take: unused },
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
      setPinned: unused,
      delete: unused,
      list: req('session.list'),
    },
    attachment: { save: req('attachment.save') },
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
    disconnect() {
      for (const h of lost) h();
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

/** core에 닿지 않는 동안: session.open 요청은 답 없이 기다린다(다시 붙기를 기다리는 요청처럼). */
const unreachable = (core: ReturnType<typeof fakeCore>) => {
  core.replies['session.open'] = () => new Promise(() => undefined);
};

const noHandlers = { reveal: () => undefined, openTab: () => undefined, listed: () => undefined };
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const inputsSent = (core: ReturnType<typeof fakeCore>) =>
  core.sent('session.input').map((c) => Buffer.from(c.params.dataBase64 as string, 'base64').toString('utf8'));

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

  describe('입력 보관', () => {
    it('새 탭이 첫 snapshot 전에 받은 입력은 모아 두었다가 snapshot 뒤 차례로 보낸다', async () => {
      const core = fakeCore();
      const hub = new TabHub(core.api);
      const tab = new SessionTab(hub, { harness: 'claude', title: 'Claude' });
      tab.fit = { cols: 100, rows: 30 };
      tab.attachView(fakeView().view);
      let answer!: () => void;
      core.replies['session.create'] = () =>
        new Promise((r) => (answer = () => r({ sessionId: 's5', snapshot: { seq: 0, dataBase64: '' } })));

      const creating = tab.create('/ws');
      await flush();
      tab.input('a');
      tab.input('b');
      assert.equal(core.sent('session.input').length, 0);
      answer();
      await creating;
      await flush();

      assert.deepEqual(inputsSent(core), ['a', 'b']);
      assert.ok(core.sent('session.input').every((c) => c.params.sessionId === 's5'));
    });


    // 입력 답을 시험이 정한다. 부른 차례대로 deferred가 쌓인다.
    function inputReplies(core: ReturnType<typeof fakeCore>) {
      const pending: Array<{ data: string; ok(): void; fail(e: Error): void }> = [];
      core.replies['session.input'] = (p) =>
        new Promise((ok, fail) =>
          pending.push({ data: Buffer.from(p.dataBase64 as string, 'base64').toString('utf8'), ok: () => ok({}), fail }),
        );
      return pending;
    }

    it('앞 입력의 답을 받은 뒤 다음 입력을 보낸다 — 다시 붙는 중 앞 입력이 거절되고 뒤 입력이 먼저 들어가 순서가 바뀌지 않게', async () => {
      const core = fakeCore();
      core.replies['session.list'] = () => [];
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { tab } = await openTab(core, hub, 3);
      const pending = inputReplies(core);
      let reopen!: () => void;
      core.replies['session.open'] = () => new Promise((r) => (reopen = () => r(snap(0))));

      tab.input('A'); // 끊긴 사이 대기열에 들어가 새 core에 다시 열기보다 먼저 나간다
      tab.input('B');
      await flush();
      assert.deepEqual(pending.map((p) => p.data), ['A']);

      core.connect(true);
      pending[0].fail(new CoreRequestError('도는 세션이 아니다', 'not-found'));
      await flush();
      tab.input('C');
      await flush();
      assert.deepEqual(pending.map((p) => p.data), ['A']);

      reopen();
      for (let i = 1; i <= 3; i++) {
        await flush();
        await flush();
        pending[i]?.ok();
      }
      assert.deepEqual(pending.map((p) => p.data), ['A', 'A', 'B', 'C']);
    });

    it('다시 연 snapshot 뒤에 거절 답이 오면 그 입력을 다시 보낸다 — 사라지지 않게', async () => {
      const core = fakeCore();
      core.replies['session.list'] = () => [];
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { tab } = await openTab(core, hub, 3);
      const pending = inputReplies(core);

      tab.input('A');
      await flush();
      core.replies['session.open'] = () => snap(0);
      core.connect(true);
      await flush();
      pending[0].fail(new CoreRequestError('도는 세션이 아니다', 'not-found'));
      await flush();
      await flush();

      assert.deepEqual(pending.map((p) => p.data), ['A', 'A']);
    });

    it('지금 그린 화면에서 보낸 입력이 거절되면(프로세스가 끝남 등) 다시 보내지 않고 다음 입력으로 간다', async () => {
      const core = fakeCore();
      const { tab } = await openTab(core, new TabHub(core.api), 3);
      const pending = inputReplies(core);

      tab.input('A');
      tab.input('B');
      await flush();
      pending[0].fail(new CoreRequestError('도는 세션이 아니다', 'not-found'));
      await flush();
      await flush();

      assert.deepEqual(pending.map((p) => p.data), ['A', 'B']);
    });

    it('끊긴 연결에 나간 입력은 다시 보내지 않고, 그 뒤 입력은 다시 연 snapshot 뒤에 보낸다', async () => {
      const core = fakeCore();
      core.replies['session.list'] = () => [];
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { tab } = await openTab(core, hub, 3);
      const pending = inputReplies(core);

      tab.input('lost');
      await flush();
      pending[0].fail(new CoreRequestError('끊겼다', 'disconnected'));
      await flush();
      unreachable(core);
      tab.input('next');
      await flush();
      assert.deepEqual(pending.map((p) => p.data), ['lost']);

      core.replies['session.open'] = () => snap(0);
      core.connect(true);
      await flush();
      await flush();

      assert.deepEqual(pending.map((p) => p.data), ['lost', 'next']);
    });
  });

  describe('연결이 끝날 때 입력', () => {
    it('연결이 끝났다는 알림(onDisconnected)을 받은 뒤의 입력은 다시 연 snapshot 뒤에 보낸다', async () => {
      const core = fakeCore();
      core.replies['session.list'] = () => [];
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { tab } = await openTab(core, hub, 3);

      unreachable(core);
      core.disconnect();
      tab.input('x');
      await flush();
      assert.equal(core.sent('session.input').length, 0);

      core.replies['session.open'] = () => snap(0);
      core.connect(true);
      await flush();
      await flush();
      assert.deepEqual(inputsSent(core), ['x']);
    });

    it('다시 붙기가 실패해 서 있어도 입력이 session.open을 보내 깨우고, 그 snapshot 뒤에 입력을 보낸다', async () => {
      const core = fakeCore();
      core.replies['session.list'] = () => [];
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { tab } = await openTab(core, hub, 3);

      core.disconnect(); // 다시 붙지 못한 채 선다: onConnected가 오지 않는다
      const opens = core.sent('session.open').length;
      tab.input('x');
      tab.input('y'); // 깨우는 open은 하나만 나간다
      await flush();
      await flush();

      assert.equal(core.sent('session.open').length, opens + 1);
      assert.deepEqual(inputsSent(core), ['x', 'y']);
    });

    it('core.closing 뒤 늦게 온 open 답의 snapshot은 그리지 않고, 보내기를 다시 열지도 않는다', async () => {
      const core = fakeCore();
      core.replies['session.list'] = () => [];
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { tab, v } = await openTab(core, hub, 3);
      let answer!: () => void;
      core.replies['session.open'] = () => new Promise((r) => (answer = () => r(snap(9))));
      const reopening = tab.open();
      await flush();

      core.disconnect(); // 내려가는 core가 이 연결의 끝을 알렸다
      unreachable(core);
      answer(); // 그런데 앞서 보낸 open의 답이 늦게 온다
      await reopening;
      tab.input('x');
      await flush();

      assert.equal(v.posted.filter((m) => m.type === 'snapshot').length, 1, '처음 snapshot만 그렸다');
      assert.equal(core.sent('session.input').length, 0);
    });

    it('core가 내려가는 중(closing)이라 거절한 입력은 버리지 않고, 뒤 입력과 함께 다시 연 snapshot 뒤 차례로 보낸다', async () => {
      const core = fakeCore();
      core.replies['session.list'] = () => [];
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { tab } = await openTab(core, hub, 3);
      let n = 0;
      core.replies['session.input'] = () => {
        n += 1;
        if (n === 1) throw new CoreRequestError('내려가는 중', 'closing');
        return {};
      };

      tab.input('A');
      await flush();
      await flush();
      unreachable(core);
      tab.input('B');
      await flush();
      assert.deepEqual(inputsSent(core), ['A']);

      core.replies['session.open'] = () => snap(0);
      core.connect(true);
      for (let i = 0; i < 4; i++) await flush();
      assert.deepEqual(inputsSent(core), ['A', 'A', 'B']);
    });
  });

  describe('다시 열기 실패', () => {
    it('resync 뒤 다시 열기가 실패하면(시한 등) 간격을 두고 다시 열고, 성공한 snapshot부터 출력을 이어 그린다', async () => {
      const core = fakeCore();
      const hub = new TabHub(core.api);
      hub.retryDelay = () => 0;
      hub.wire(noHandlers);
      const { v } = await openTab(core, hub, 5);
      let n = 0;
      core.replies['session.open'] = () => {
        n += 1;
        if (n === 1) throw new CoreRequestError('답이 없다', 'timeout');
        return snap(9);
      };

      core.emit('session.resync', { sessionId: 's1' });
      await sleep(20);
      core.emit('session.output', out('s1', 10));

      assert.equal(core.sent('session.open').length, 3);
      assert.deepEqual(v.drawnOutputs(), ['out10']);
    });

    it('다시 열기가 기다리는 사이 탭을 닫았으면 늦게 온 답을 받는 즉시 뗀다 — 닫은 탭이 세션에 다시 붙어 남지 않게', async () => {
      const core = fakeCore();
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { tab } = await openTab(core, hub, 5);
      let answer!: () => void;
      core.replies['session.open'] = () => new Promise((r) => (answer = () => r(snap(9))));
      core.replies['session.closePlan'] = () => ({ working: false, otherViewers: 0 });

      core.emit('session.resync', { sessionId: 's1' });
      await flush();
      await tab.requestClose({ shuttingDown: false, askDisabled: false, ask: async () => true });
      answer();
      await flush();
      await flush();

      assert.deepEqual(core.calls.filter((c) => c.method !== 'session.closePlan').map((c) => c.method).slice(-3), [
        'session.open',
        'session.detach',
        'session.detach',
      ]);
    });

    it('연결이 끊긴 것을 안 뒤에는 다시 열기를 보내지 않고, 다시 붙을 때 연다', async () => {
      const core = fakeCore();
      core.replies['session.list'] = () => [];
      const hub = new TabHub(core.api);
      hub.retryDelay = () => 5;
      hub.wire(noHandlers);
      await openTab(core, hub, 5);
      const other = new SessionTab(hub, { sessionId: 's2', harness: 'codex', title: 'Codex' });
      hub.add(other);
      other.fit = { cols: 100, rows: 30 };
      other.attachView(fakeView().view);
      await other.open();
      core.replies['session.open'] = () => {
        throw new CoreRequestError('답이 없다', 'timeout');
      };
      core.replies['session.input'] = () => {
        throw new CoreRequestError('끊겼다', 'disconnected');
      };

      core.emit('session.resync', { sessionId: 's1' }); // 실패 → 5ms 뒤 다시 열기 예약
      other.input('x'); // 끊김을 알게 된다
      await sleep(30);
      assert.equal(core.sent('session.open').length, 3);

      core.replies['session.open'] = () => snap(9);
      core.connect(true);
      await flush();
      assert.equal(core.sent('session.open').length, 5);
    });
  });

  it('새 세션의 id를 받으면 뷰에 알린다 — 활성인 새 탭이 사이드바 목록 선택을 맞추게', async () => {
    const core = fakeCore();
    const tab = new SessionTab(new TabHub(core.api), { harness: 'claude', title: 'Claude' });
    tab.fit = { cols: 100, rows: 30 };
    const assigned: string[] = [];
    tab.attachView({ ...fakeView().view, sessionAssigned: (id: string) => assigned.push(id) } as TabView);
    core.replies['session.create'] = () => ({ sessionId: 's7', snapshot: { seq: 0, dataBase64: '' } });

    await tab.create('/ws');

    assert.deepEqual(assigned, ['s7']);
  });

  it('웹뷰가 서기 전에 세션이 지워졌으면 붙는 순간 탭을 닫는다', () => {
    const core = fakeCore();
    const hub = new TabHub(core.api);
    hub.wire(noHandlers);
    const tab = new SessionTab(hub, { sessionId: 's1', harness: 'claude', title: 'Claude' });
    hub.add(tab);

    core.emit('session.removed', { sessionId: 's1' });
    const v = fakeView();
    tab.attachView(v.view);

    assert.equal(v.closed(), 1);
  });

  describe('웹뷰 xterm 쓰기 줄', () => {
    // 웹뷰 스크립트에 그대로 들어가는 원문을 돌린다. xterm은 write를 줄에 넣고 나중에 해석하지만 reset·resize는 바로 한다.
    const createTermQueue = new Function(`${TERM_QUEUE_JS}\nreturn createTermQueue;`)() as (
      term: unknown,
      onFail?: () => void,
      maxParsing?: number,
      redrawDelayMs?: number,
      maxRedrawDelayMs?: number,
    ) => {
      write(data: string): void;
      sync(fn: () => void): void;
      snapshotArrived(): void;
      recovered(): void;
    };

    it('reset·크기 바꾸기는 앞서 넣은 출력이 다 해석된 뒤에 돌고, 뒤 출력은 그 다음에 넣는다', () => {
      const log: string[] = [];
      const done: Array<() => void> = [];
      const q = createTermQueue({
        write: (data: string, cb: () => void) => {
          log.push(`write ${data}`);
          done.push(cb);
        },
      });

      q.write('old');
      q.sync(() => log.push('reset·resize'));
      q.write('snapshot');
      assert.deepEqual(log, ['write old']);

      done.shift()!();
      assert.deepEqual(log, ['write old', 'reset·resize', 'write snapshot']);
    });

    it('xterm이 write를 거절하면(해석 못 한 출력이 너무 많음) 줄을 되돌리고 새 snapshot을 청한다 — 뒤 크기 바꾸기가 멈추지 않게', () => {
      const log: string[] = [];
      let redraw = 0;
      const q = createTermQueue(
        {
          write: () => {
            throw new Error('write data discarded, use flow control to avoid losing data');
          },
        },
        () => (redraw += 1),
      );

      q.write('flood');
      q.sync(() => log.push('resize'));

      assert.equal(redraw, 1);
      assert.deepEqual(log, ['resize']);
    });

    it('쓰기가 실패한 뒤 온 snapshot의 reset은 실패 전에 xterm에 넘긴 쓰기의 해석이 끝난 뒤에 돈다', () => {
      const log: string[] = [];
      const done: Array<() => void> = [];
      const q = createTermQueue(
        {
          write: (data: string, cb: () => void) => {
            if (data === 'boom') throw new Error('write data discarded');
            log.push(`write ${data}`);
            done.push(cb);
          },
        },
        () => log.push('redraw'),
      );

      q.write('old');
      q.write('boom');
      q.snapshotArrived();
      q.sync(() => log.push('reset'));
      assert.deepEqual(log, ['write old', 'redraw']);

      done.shift()!();
      assert.deepEqual(log, ['write old', 'redraw', 'reset']);
    });

    it('새 snapshot을 받기 전 실패가 거듭돼도 redraw는 한 번만 청한다', async () => {
      let redraw = 0;
      const q = createTermQueue(
        {
          write: () => {
            throw new Error('write data discarded');
          },
        },
        () => (redraw += 1),
        undefined,
        5,
      );

      q.write('a');
      q.write('b');
      await sleep(20);

      assert.equal(redraw, 1);
    });

    // setTimeout을 시험이 쥔다 — 청하는 간격을 기다리지 않고 센다.
    const withTimers = () => {
      const timers: Array<{ ms: number; fire(): void }> = [];
      const make = new Function('setTimeout', `${TERM_QUEUE_JS}\nreturn createTermQueue;`)((fire: () => void, ms: number) => {
        timers.push({ ms, fire });
        return timers.length;
      }) as typeof createTermQueue;
      return { timers, make };
    };
    const brokenTerm = {
      write: () => {
        throw new Error('write data discarded');
      },
    };

    it('복구가 연달아 실패하면 간격을 두 배씩 늘려 상한까지 가고, 상한 뒤에도 그 간격으로 계속 청한다', () => {
      const { timers, make } = withTimers();
      let redraw = 0;
      const q = make(brokenTerm, () => (redraw += 1), undefined, 10, 40);
      const failAgain = () => {
        q.snapshotArrived();
        q.write('x');
      };

      q.write('x');
      assert.equal(redraw, 1);
      for (let i = 0; i < 5; i++) {
        failAgain();
        timers[i].fire();
      }

      assert.deepEqual(timers.map((t) => t.ms), [10, 20, 40, 40, 40]);
      assert.equal(redraw, 6, '상한 뒤에도 다시 그릴 길이가 남는다');
    });

    it('복구된 snapshot(실패 없이 끝난 것) 뒤에는 간격을 처음부터 센다', () => {
      const { timers, make } = withTimers();
      let redraw = 0;
      const q = make(brokenTerm, () => (redraw += 1), undefined, 10, 40);
      q.write('x');
      q.snapshotArrived();
      q.write('x');
      assert.equal(timers.length, 1, '두 번째는 간격을 둔다');
      timers[0].fire();
      assert.equal(redraw, 2);

      q.snapshotArrived();
      q.recovered();
      q.write('x');
      assert.equal(redraw, 3, '처음부터 세므로 바로 청한다');
      assert.equal(timers.length, 1);
    });

    it('snapshot의 reset·크기 바꾸기가 실패했으면 그 snapshot은 복구로 세지 않는다 — 간격이 처음으로 돌아가 같은 실패를 빠르게 되풀이하지 않게', () => {
      const { timers, make } = withTimers();
      let redraw = 0;
      const q = make({ write: (_d: string, cb: () => void) => cb() }, () => (redraw += 1), undefined, 10, 40);
      // 웹뷰가 snapshot을 받을 때의 순서 그대로: 도착 → reset·크기 → 그리기 → 복구 표시
      const snapshot = () => {
        q.snapshotArrived();
        q.sync(() => {
          throw new Error('reset 실패');
        });
        q.write('snap');
        q.sync(() => q.recovered());
      };

      snapshot();
      assert.equal(redraw, 1);
      snapshot();
      assert.equal(redraw, 1, '두 번째 실패는 바로 청하지 않고 간격을 둔다');
      assert.equal(timers.length, 1);
    });

    it('해석 중인 출력이 상한을 넘으면 다음 출력은 앞 출력의 해석이 끝난 뒤에 넘긴다', () => {
      const log: string[] = [];
      const done: Array<() => void> = [];
      const q = createTermQueue(
        {
          write: (data: string, cb: () => void) => {
            log.push(data);
            done.push(cb);
          },
        },
        () => undefined,
        4,
      );

      q.write('abcd');
      q.write('e');
      assert.deepEqual(log, ['abcd']);

      done.shift()!();
      assert.deepEqual(log, ['abcd', 'e']);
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

    // 잡는 결함: 고정된 세션의 탭을 닫으면 세션이 끝난다. 창을 닫을 때까지 되살리려 하거나, 고정을 풀어도 계속 되살린다.
    it('고정된 세션이면 묻지 않고 탭을 남긴다. 창이 내려가는 중이거나 고정을 풀었으면 닫는다', async () => {
      const core = fakeCore();
      const hub = new TabHub(core.api);
      const { tab } = await openTab(core, hub, 1);
      const list = async (pinnedAt?: string) => {
        core.replies['session.list'] = () => [{ sessionId: 's1', model: 'claude', cwd: '/', pinnedAt }];
        await hub.refresh(noHandlers);
      };
      await list('2026-12-28T00:00:00Z');
      assert.equal(await tab.requestClose(ctx(true)), 'kept');
      assert.equal(core.sent('session.detach').length, 0);
      await list();
      assert.equal(await tab.requestClose(ctx(true)), 'closed');

      const second = await openTab(core, hub, 1);
      await list('2026-12-28T00:00:00Z');
      assert.equal(await second.tab.requestClose({ ...ctx(true), shuttingDown: true }), 'closed');
    });

    // 잡는 결함: 아직 보지 않은 고정 세션의 탭이 세션에 붙지 않는다. 그 탭을 처음 볼 때 세션이 끊긴다. core가 끝내라고 해도 붙은 채 남는다.
    it('보지 않은 탭도 세션에 붙고, 웹뷰가 서면 끊지 않고 넘겨준다', async () => {
      const core = fakeCore();
      const hub = new TabHub(core.api);
      const item = { sessionId: 's1', model: 'claude', cwd: '/', title: 'A' } as never;
      core.replies['session.open'] = () => snap(1);
      hub.hold(item);
      await flush();
      assert.deepEqual(core.sent('session.open').map((c) => c.params.sessionId), ['s1']);

      const { tab } = await openTab(core, hub, 1);
      assert.equal(hub.get('s1'), tab);
      assert.equal(core.sent('session.detach').length, 0);

      hub.remove(tab);
      hub.hold(item);
      await flush();
      hub.get('s1')!.onCloseTab();
      assert.equal(core.sent('session.detach').length, 1);
      assert.equal(hub.get('s1'), undefined);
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

    // 잡는 결함: 세션이 끝났는데 탭이 죽은 화면으로 남거나, 고정된 세션이라고 · 확인 창에서 '취소'를 골랐다고 끝난 탭을 되살린다. 패널이 다
    // 닫히기 전에 같은 세션이 다시 열리면 옛 탭이 열린 것으로 쳐 새 탭이 뜨지 않는다. 비정상 종료를 알리지 않거나 우리가 끝낸 것에도 알린다.
    it('세션이 끝나면 고정됐거나 확인 창이 떠 있어도 탭을 닫고, 하니스가 스스로 0이 아닌 코드로 끝났을 때만 알린다', async () => {
      const win = vscode.window as unknown as Record<string, unknown>;
      const original = win.showWarningMessage;
      const shown: unknown[][] = [];
      win.showWarningMessage = (...args: unknown[]) => (shown.push(args), Promise.resolve(undefined));
      try {
        const core = fakeCore();
        const hub = new TabHub(core.api);
        hub.wire(noHandlers);
        core.replies['session.closePlan'] = () => ({ working: true, otherViewers: 0 });

        const { tab, v } = await openTab(core, hub, 1);
        tab.pinned = true;
        core.emit('session.exit', { sessionId: 's1', code: 137, spontaneous: true });
        assert.equal(v.closed(), 1);
        assert.equal(hub.get('s1'), undefined);
        assert.equal(await tab.requestClose(ctx(false)), 'closed');
        assert.deepEqual(shown, [['The session ended unexpectedly. Claude · Error code 137']]);

        const asking = await openTab(core, hub, 1);
        const result = await asking.tab.requestClose({
          ...ctx(false),
          ask: async () => {
            core.emit('session.exit', { sessionId: 's1', code: 143 });
            return false;
          },
        });
        assert.equal(result, 'closed');
        assert.equal(shown.length, 1);
        assert.equal(core.sent('session.detach').length, 0);
      } finally {
        win.showWarningMessage = original;
      }
    });

    // 잡는 결함: core가 세션을 끝내려 탭을 닫으라고 했는데(agent stop·정리·삭제) 탭이 남아 끝난 PTY 화면이 보이거나,
    // 진행 중이라고 확인 창을 띄우거나, 떼지 않아 끝내기가 실패했을 때 아무도 보지 않는 세션이 남는다(spec/03 5.5절).
    it('core가 탭을 닫으라고 하면 진행 중이어도 묻지 않고 닫고 뗀다', async () => {
      const core = fakeCore();
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { tab, v } = await openTab(core, hub, 1);
      core.replies['session.closePlan'] = () => ({ working: true, otherViewers: 0 });
      let asked = 0;

      core.emit('session.closeTab', { sessionId: 's1' });
      const result = await tab.requestClose({ ...ctx(false), ask: async () => (asked++, false) });

      assert.equal(v.closed(), 1);
      assert.equal(result, 'closed');
      assert.equal(asked, 0);
      assert.deepEqual(core.sent('session.detach').map((c) => c.params), [{ sessionId: 's1' }]);
    });

    // 잡는 결함: 다른 화면이 이 폴더의 프로젝트를 지울 때 답하지 않아 삭제가 거절되거나, 세션 탭을 닫지 않고 남긴다. 다른
    // 프로젝트를 지우는 알림에 이 창의 탭을 닫는다.
    it('다른 화면이 이 프로젝트를 지우면 세션 탭을 닫고 답한다', async () => {
      const core = fakeCore();
      core.replies['workspace.released'] = () => ({});
      const hub = new TabHub(core.api);
      hub.wire(noHandlers);
      const { v } = await openTab(core, hub, 1);

      core.emit('workspace.release', { requestId: 'r1', workspaceId: 'other', phase: 'close' });
      core.emit('workspace.release', { requestId: 'r2', workspaceId: 'w1', phase: 'save' });
      assert.equal(v.closed(), 0);
      core.emit('workspace.release', { requestId: 'r3', workspaceId: 'w1', phase: 'close' });
      await flush();

      assert.equal(v.closed(), 1);
      assert.deepEqual(
        core.sent('workspace.released').map((c) => c.params),
        ['r1', 'r2', 'r3'].map((requestId) => ({ requestId, unsaved: [] })),
      );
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
      const saved = { serializer: win.registerWebviewPanelSerializer, theme: win.activeColorTheme, tabGroups: win.tabGroups };
      win.registerWebviewPanelSerializer = () => ({ dispose: () => undefined });
      win.activeColorTheme = { kind: 2 };
      win.tabGroups = { onDidChangeTabs: () => ({ dispose: () => undefined }) };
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
        win.tabGroups = saved.tabGroups;
      }
    }

    it('스크립트가 문법 오류 없이 파싱되고 채우지 못한 템플릿 자리가 없다', () => {
      const doc = html('Claude');
      const m = /<script nonce="[^"]+">([\s\S]*?)<\/script>/.exec(doc);
      assert.ok(m, '스크립트를 찾지 못했다');
      assert.doesNotThrow(() => new Function(m[1]));
      assert.equal(/\$\{/.test(doc), false);
    });

    it('CSP가 style 속성을 막으므로 렌더된 HTML에 인라인 style 속성이 없다', () => {
      assert.equal(/\sstyle\s*=/.test(html('Claude')), false);
    });

    it('세션 이름에 닫는 script 태그가 있어도 스크립트 블록을 벗어나지 못한다', () => {
      const doc = html('</script><script>alert(1)</script>');
      assert.equal(doc.split('<script nonce=').length - 1, 6); // xterm·fit·webgl·unicode11·터미널 입력 규칙 + 본문
      assert.equal(doc.includes('alert(1)</script>'), false);
    });

    it('뒤로 열려 컨테이너가 0×0일 때는 2×1로 알리지 않고, 크기가 잡히면 지연 없이 실제 크기를 알린다', () => {
      const doc = html('Sub');
      const m = /<script nonce="[^"]+">([\s\S]*?)<\/script>/.exec(doc);
      assert.ok(m);

      const posted: Array<Record<string, unknown>> = [];
      let resizeCb: (() => void) | undefined;
      let timerScheduled = false;
      const box = { clientWidth: 0, clientHeight: 0 };
      const makeEl = (): Record<string, unknown> => ({
        classList: { add: () => undefined, remove: () => undefined, toggle: () => undefined, contains: () => false },
        dataset: {},
        addEventListener: () => undefined,
        focus: () => undefined,
        closest: () => null,
        querySelector: () => ({ textContent: '' }),
        innerHTML: '',
        value: '',
      });
      const container = { ...makeEl(), get clientWidth() { return box.clientWidth; }, get clientHeight() { return box.clientHeight; } };
      let termSize = { cols: 80, rows: 24, fontSize: 13 };

      class FakeTerminal {
        options = { theme: {}, fontSize: 13 };
        unicode = { activeVersion: '6' };
        get cols() { return termSize.cols; }
        get rows() { return termSize.rows; }
        loadAddon() {}
        element?: { parentElement: unknown };
        open(el: unknown) { this.element = { parentElement: el }; }
        focus() {}
        reset() {}
        write(_d: unknown, cb?: () => void) { cb?.(); }
        resize(cols: number, rows: number) { termSize = { cols, rows, fontSize: this.options.fontSize }; }
      }
      // 실제 @xterm/addon-fit은 0×0 컨테이너에서 Math.max(2, …)·Math.max(1, …)로 2×1을 돌려준다.
      class FakeFitAddon {
        proposeDimensions() {
          return {
            cols: Math.max(2, Math.floor(container.clientWidth / 8)),
            rows: Math.max(1, Math.floor(container.clientHeight / 16)),
          };
        }
      }
      class FakeRO {
        private readonly cb: () => void;
        constructor(cb: () => void) {
          this.cb = cb;
        }
        observe(el: unknown) { if (el === container) resizeCb = this.cb; }
        disconnect() {}
      }
      // 크기 규칙은 웹뷰가 싣는 실제 것을 쓴다(ESM이라 esbuild.mjs처럼 묶어 읽는다).
      const layout = { exports: {} as Record<string, unknown> };
      const built = buildSync({ entryPoints: [join(__dirname, '../../../packages/ui/src/terminal/layout.ts')], format: 'cjs', write: false });
      new Function('module', built.outputFiles[0].text)(layout);
      const erganeTerminal = {
        hostOs: 'macos',
        attachInputRules: () => undefined,
        attachWindowsClipboard: () => ({ onKey: () => true }),
        xtermPtyOptions: () => ({}),
        ownsPty: layout.exports.ownsPty,
        layoutToPty: layout.exports.layoutToPty,
        partsOf: () => [],
        sendInParts: () => Promise.resolve(''),
      };

      const fn = new Function(
        'acquireVsCodeApi',
        'window',
        'document',
        'getComputedStyle',
        'MutationObserver',
        'ResizeObserver',
        'Terminal',
        'Unicode11Addon',
        'FitAddon',
        'WebglAddon',
        'ErganeTerminal',
        'setTimeout',
        'clearTimeout',
        m[1],
      );
      fn(
        () => ({ postMessage: (msg: Record<string, unknown>) => posted.push(msg), setState: () => undefined }),
        { addEventListener: () => undefined },
        {
          body: makeEl(),
          activeElement: null,
          getElementById: (id: string) => (id === 'terminal-container' ? container : makeEl()),
          addEventListener: () => undefined,
        },
        () => ({ getPropertyValue: () => '' }),
        class { observe() {} },
        FakeRO,
        FakeTerminal,
        { Unicode11Addon: class {} },
        { FitAddon: FakeFitAddon },
        { WebglAddon: class { onContextLoss() {} dispose() {} } },
        erganeTerminal,
        () => { timerScheduled = true; return 1; },
        () => undefined,
      );

      assert.deepEqual(posted, [{ type: 'ready', cols: 0, rows: 0, measured: false }]);
      assert.deepEqual({ cols: termSize.cols, rows: termSize.rows }, { cols: 80, rows: 24 });

      box.clientWidth = 880;
      box.clientHeight = 640;
      assert.ok(resizeCb, 'ResizeObserver가 컨테이너를 감시해야 한다');
      resizeCb();
      assert.equal(timerScheduled, false, '처음 보일 때는 200ms 디바운스 없이 즉시 알려야 한다');
      assert.deepEqual(posted[1], { type: 'fit', cols: 110, rows: 40 });
    });
  });

  describe('탭 자리 잡기와 잠금·해제(spec/02 2.8절)', () => {
    interface SimTab {
      label: string;
      input: unknown;
      isActive: boolean;
      group: SimGroup;
    }
    interface SimGroup {
      viewColumn: number;
      isActive: boolean;
      activeTab: SimTab | undefined;
      tabs: SimTab[];
      locked: boolean;
    }
    interface SimPanel {
      title: string;
      viewColumn: number;
      active: boolean;
      visible: boolean;
      iconPath?: unknown;
      reveals: Array<{ column: number | undefined; preserveFocus: boolean }>;
      webview: {
        html: string;
        options: unknown;
        cspSource: string;
        asWebviewUri: (u: unknown) => unknown;
        postMessage: (m: unknown) => Promise<boolean>;
        onDidReceiveMessage: (h: (m: Record<string, unknown>) => void) => { dispose(): void };
      };
      onDidDispose: (h: () => void) => { dispose(): void };
      onDidChangeViewState: (h: (e: { webviewPanel: SimPanel }) => void) => { dispose(): void };
      reveal(column?: number, preserveFocus?: boolean): void;
      dispose(): void;
      sendFromWebview(m: Record<string, unknown>): void;
      tab: SimTab;
    }

    function setupHost() {
      const win = vscode.window as unknown as Record<string, unknown>;
      const saved = {
        tabGroups: win.tabGroups,
        createWebviewPanel: win.createWebviewPanel,
        registerWebviewPanelSerializer: win.registerWebviewPanelSerializer,
        showWarningMessage: win.showWarningMessage,
        showTextDocument: win.showTextDocument,
        executeCommand: vscode.commands.executeCommand,
      };
      const tabListeners = new Set<(e: { opened: SimTab[]; closed: SimTab[]; changed: SimTab[] }) => void>();
      const groupListeners = new Set<() => void>();
      const groups: SimGroup[] = [];
      const createdPanels: SimPanel[] = [];
      const commandLog: Array<{ cmd: string; args: unknown[]; activeCol: number | undefined }> = [];
      let failNewGroup = false;
      let warningAnswer: 'close' | 'cancel' = 'close';
      let onWarningShown: (() => void) | undefined;

      const renumber = () => {
        groups.forEach((g, i) => {
          g.viewColumn = i + 1;
        });
      };
      const activeGroup = (): SimGroup => groups.find((g) => g.isActive) ?? groups[0];
      const setActiveGroup = (target: SimGroup) => {
        for (const g of groups) g.isActive = g === target;
        syncPanels();
      };
      const selectTab = (group: SimGroup, tab: SimTab | undefined) => {
        group.activeTab = tab;
        for (const t of group.tabs) t.isActive = t === tab;
        syncPanels();
      };
      const addGroup = (afterIndex: number): SimGroup => {
        const g: SimGroup = { viewColumn: 0, isActive: false, activeTab: undefined, tabs: [], locked: false };
        groups.splice(afterIndex + 1, 0, g);
        renumber();
        return g;
      };
      const addFileTab = (col: number, name: string, makeActive = true): SimTab => {
        const g = groups.find((x) => x.viewColumn === col)!;
        const t: SimTab = { label: name, input: new vscode.TabInputText(vscode.Uri.file(`/${name}`)), isActive: false, group: g };
        g.tabs.push(t);
        if (makeActive) selectTab(g, t);
        return t;
      };

      const panelMeta = new Map<
        SimPanel,
        {
          onMsg: Array<(m: Record<string, unknown>) => void>;
          onDispose: Array<() => void>;
          onView: Array<(e: { webviewPanel: SimPanel }) => void>;
          disposed: boolean;
        }
      >();

      function syncPanels() {
        for (const [p, meta] of panelMeta) {
          if (meta.disposed) continue;
          const g = p.tab.group;
          const col = g.viewColumn;
          const visible = g.activeTab === p.tab;
          const active = g.isActive && visible;
          const changed = p.viewColumn !== col || p.visible !== visible || p.active !== active;
          p.viewColumn = col;
          p.visible = visible;
          p.active = active;
          if (changed) for (const h of meta.onView) h({ webviewPanel: p });
        }
      }

      addGroup(-1);
      groups[0].isActive = true;

      win.registerWebviewPanelSerializer = () => ({ dispose: () => undefined });
      win.showWarningMessage = (_msg: unknown, _opts: unknown, closeItem: unknown, cancelItem: unknown) =>
        new Promise((resolve) => {
          onWarningShown?.();
          setImmediate(() => resolve(warningAnswer === 'close' ? closeItem : cancelItem));
        });
      win.tabGroups = {
        get all() { return groups; },
        get activeTabGroup() { return activeGroup(); },
        onDidChangeTabs: (h: (e: { opened: SimTab[]; closed: SimTab[]; changed: SimTab[] }) => void) => {
          tabListeners.add(h);
          return { dispose: () => tabListeners.delete(h) };
        },
        onDidChangeTabGroups: (h: () => void) => {
          groupListeners.add(h);
          return { dispose: () => groupListeners.delete(h) };
        },
      };

      win.showTextDocument = async (uri: vscode.Uri, options: { viewColumn: number }) => {
        const g = groups.find((x) => x.viewColumn === options.viewColumn)!;
        selectTab(g, g.tabs.find((t) => (t.input as { uri?: vscode.Uri }).uri?.toString() === uri.toString()));
      };

      win.createWebviewPanel = (
        viewType: string,
        title: string,
        showOptions: { viewColumn: number; preserveFocus?: boolean },
      ): SimPanel => {
        const g = groups.find((x) => x.viewColumn === showOptions.viewColumn) ?? activeGroup();
        const tab: SimTab = {
          label: title,
          input: new vscode.TabInputWebview(`mainThreadWebview-${viewType}`),
          isActive: false,
          group: g,
        };
        g.tabs.push(tab);
        if (!showOptions.preserveFocus) setActiveGroup(g);

        const meta = {
          onMsg: [] as Array<(m: Record<string, unknown>) => void>,
          onDispose: [] as Array<() => void>,
          onView: [] as Array<(e: { webviewPanel: SimPanel }) => void>,
          disposed: false,
        };
        // 실제 VS Code처럼 onDidDispose가 지난 패널의 속성은 읽으면 예외를 던진다.
        let dead = false;
        const props = { viewColumn: g.viewColumn, active: false, visible: false };
        const alive = <K extends keyof typeof props>(key: K): (typeof props)[K] => {
          if (dead) throw new Error('Webview is disposed');
          return props[key];
        };
        const panel: SimPanel = {
          title,
          get viewColumn() { return alive('viewColumn'); },
          set viewColumn(v: number) { props.viewColumn = v; },
          get active() { return alive('active'); },
          set active(v: boolean) { props.active = v; },
          get visible() { return alive('visible'); },
          set visible(v: boolean) { props.visible = v; },
          reveals: [],
          tab,
          webview: {
            html: '',
            options: {},
            cspSource: 'vscode-webview://sim',
            asWebviewUri: (u) => u,
            postMessage: () => Promise.resolve(true),
            onDidReceiveMessage: (h) => {
              meta.onMsg.push(h);
              return { dispose: () => undefined };
            },
          },
          onDidDispose: (h) => {
            meta.onDispose.push(h);
            return { dispose: () => undefined };
          },
          onDidChangeViewState: (h) => {
            meta.onView.push(h);
            return { dispose: () => undefined };
          },
          reveal(col?: number, preserveFocus = false) {
            this.reveals.push({ column: col, preserveFocus });
            const target = (col !== undefined ? groups.find((x) => x.viewColumn === col) : tab.group) ?? tab.group;
            if (!preserveFocus) setActiveGroup(target);
            selectTab(target, tab);
          },
          dispose() {
            if (meta.disposed) return;
            meta.disposed = true;
            const grp = tab.group;
            const idx = grp.tabs.indexOf(tab);
            if (idx >= 0) grp.tabs.splice(idx, 1);
            if (grp.activeTab === tab) {
              selectTab(grp, grp.tabs[grp.tabs.length - 1]);
            }
            if (grp.tabs.length === 0 && groups.length > 1) {
              const gi = groups.indexOf(grp);
              groups.splice(gi, 1);
              renumber();
              if (!groups.some((x) => x.isActive)) setActiveGroup(groups[Math.max(0, gi - 1)]);
              for (const h of groupListeners) h();
            }
            for (const h of tabListeners) h({ opened: [], closed: [tab], changed: [] });
            // Antigravity IDE에서는 tabGroups 닫힘 알림이 onDidDispose보다 먼저, 별도 태스크로 온다.
            setTimeout(() => {
              dead = true;
              for (const h of meta.onDispose) h();
            }, 5);
          },
          sendFromWebview(m) {
            for (const h of meta.onMsg) h(m);
          },
        };
        panelMeta.set(panel, meta);
        // VS Code는 preserveFocus=true여도 createWebviewPanel로 만든 탭을 그 칸의 앞 탭으로 올린다.
        selectTab(g, tab);
        createdPanels.push(panel);
        for (const h of tabListeners) h({ opened: [tab], closed: [], changed: [] });
        return panel;
      };

      const focusIndex: Record<string, number> = {
        'workbench.action.focusFirstEditorGroup': 0,
        'workbench.action.focusSecondEditorGroup': 1,
        'workbench.action.focusThirdEditorGroup': 2,
      };
      const cmds = vscode.commands as unknown as {
        executeCommand: (cmd: string, ...args: unknown[]) => Promise<unknown>;
      };
      cmds.executeCommand = async (cmd: string, ...args: unknown[]) => {
        commandLog.push({ cmd, args, activeCol: activeGroup()?.viewColumn });
        if (cmd === 'workbench.action.newGroupRight' || cmd === 'workbench.action.newGroupBelow') {
          if (failNewGroup) throw new Error('newGroup failed');
          const curIdx = groups.indexOf(activeGroup());
          const g = addGroup(curIdx);
          setActiveGroup(g);
          for (const h of groupListeners) h();
          return undefined;
        }
        if (cmd === 'workbench.action.lockEditorGroup') {
          activeGroup().locked = true;
          return undefined;
        }
        if (cmd === 'workbench.action.unlockEditorGroup') {
          const uri = args[0] as { toString(): string } | undefined;
          if (!uri) {
            activeGroup().locked = false;
          } else {
            const target = groups.find((g) =>
              g.tabs.some((t) => t.input instanceof vscode.TabInputText && t.input.uri.toString() === uri.toString()),
            );
            if (target) target.locked = false;
          }
          return undefined;
        }
        if (cmd in focusIndex && groups[focusIndex[cmd]]) {
          setActiveGroup(groups[focusIndex[cmd]]);
          return undefined;
        }
        if (cmd === 'vscode.getEditorLayout') {
          return { orientation: 0, groups: groups.map(() => ({ size: 1 / groups.length })) };
        }
        return undefined;
      };

      const core = fakeCore();
      core.replies['session.list'] = () => [];
      core.replies['session.open'] = () => snap(1);
      core.replies['session.create'] = () => ({ sessionId: 'created-1', snapshot: { seq: 0, dataBase64: '' } });
      core.replies['session.closePlan'] = () => ({ working: false, otherViewers: 0 });
      const subs: Array<{ dispose(): void }> = [];
      registerSessionTabs(
        { subscriptions: subs, extensionUri: vscode.Uri.file('/ext') } as unknown as vscode.ExtensionContext,
        core.api,
      );

      const cleanup = async () => {
        core.replies['session.closePlan'] = () => ({ working: false, otherViewers: 0 });
        for (const p of [...createdPanels]) p.dispose();
        await sleep(20);
        for (const s of subs) s.dispose();
        win.tabGroups = saved.tabGroups;
        win.createWebviewPanel = saved.createWebviewPanel;
        win.registerWebviewPanelSerializer = saved.registerWebviewPanelSerializer;
        win.showWarningMessage = saved.showWarningMessage;
        win.showTextDocument = saved.showTextDocument;
        (vscode.commands as unknown as { executeCommand: unknown }).executeCommand = saved.executeCommand;
        const cfg = (vscode as unknown as { configValues?: Record<string, unknown> }).configValues;
        if (cfg) delete cfg['workbench.editor.openSideBySideDirection'];
      };

      return {
        core,
        groups,
        createdPanels,
        commandLog,
        addFileTab,
        setActiveGroup,
        setFailNewGroup: (v: boolean) => { failNewGroup = v; },
        setWarningAnswer: (v: 'close' | 'cancel', onShown?: () => void) => {
          warningAnswer = v;
          onWarningShown = onShown;
        },
        cleanup,
      };
    }

    // 잡는 결함: 옛 이름의 탭을 정리하면서 이어받아 쓰는 대화 탭이나, 앞으로 나올 때 이어받을 탭까지 닫는다.
    it('옛 이름의 탭은 켜질 때 보였는데 이어받지 못한 것만 닫는다', async () => {
      const h = setupHost();
      try {
        const oldTab = (label: string): SimTab => {
          const tab = { label, input: new vscode.TabInputWebview('mainThreadWebview-agentbridge.chat'), isActive: false, group: h.groups[0] };
          h.groups[0].tabs.push(tab);
          return tab;
        };
        const dead = oldTab('Claude');
        oldTab('Claude'); // 뒤에 있던 탭
        await ChatPanel.open({ sessionId: 's1', harness: 'codex', title: 'Taken', preserveFocus: false });
        const closed: unknown[] = [];
        (vscode.window.tabGroups as unknown as { close: unknown }).close = async (tabs: unknown[]) => void closed.push(...tabs);
        await ChatPanel.closeDeadOldTabs([dead, h.createdPanels[0].tab] as unknown as vscode.Tab[]);
        assert.deepEqual(closed.map((t) => t === dead), [true]);
      } finally {
        await h.cleanup();
      }
    });

    // 잡는 결함: 창을 연 뒤 아직 보지 않은 고정 세션의 탭은 패널이 없어, 그 세션이 끝나도 탭이 남는다.
    it('아직 보지 않은 고정 세션이 끝나면 VS Code의 탭을 닫는다', async () => {
      const h = setupHost();
      try {
        const restored = { label: 'Pinned', input: new vscode.TabInputWebview('mainThreadWebview-ergane.chat'), isActive: false, group: h.groups[0] };
        h.groups[0].tabs.push(restored);
        const closed: unknown[] = [];
        (vscode.window.tabGroups as unknown as { close: unknown }).close = async (tabs: unknown[]) => void closed.push(...tabs);
        h.core.replies['session.list'] = () => [{ sessionId: 'p1', model: 'claude', title: 'Pinned', cwd: '/ws', pinnedAt: '2027-01-01T00:00:00Z' }];
        h.core.emit('sessions.changed', { workspaceId: 'w1' });
        await sleep(5);
        assert.deepEqual(h.core.sent('session.open').map((c) => c.params.sessionId), ['p1']);

        h.core.emit('session.exit', { sessionId: 'p1', code: 0, spontaneous: true });
        assert.deepEqual(closed.map((t) => t === restored), [true]);
      } finally {
        await h.cleanup();
      }
    });

    it('파일 칸을 보던 중 서브 탭 여럿이 동시에 열려도 오른쪽 새 칸 하나에 모이고, 새 칸만 잠근 뒤 보던 칸으로 포커스를 돌린다', async () => {
      const h = setupHost();
      try {
        h.addFileTab(1, 'a.ts');
        const [first, second] = await Promise.all([
          ChatPanel.open({ sessionId: 's1', harness: 'claude', title: 'Sub1', preserveFocus: true }),
          ChatPanel.open({ sessionId: 's2', harness: 'codex', title: 'Sub2', preserveFocus: true }),
        ]);
        assert.ok(first && second);

        assert.equal(h.groups.length, 2, '새 칸은 오른쪽에 하나만 생겨야 한다');
        assert.equal(h.groups[0].locked, false, '보던 파일 칸은 잠기면 안 된다');
        assert.equal(h.groups[1].locked, true, '새로 만든 세션 칸만 잠겨야 한다');
        assert.equal(h.groups[0].isActive, true, '활성 칸이 원래 보던 1번 칸으로 돌아와야 한다');
        assert.deepEqual(
          h.groups[1].tabs.map((t) => t.label),
          ['Sub1', 'Sub2'],
        );
        assert.equal(
          h.commandLog.filter((c) => c.cmd === 'workbench.action.lockEditorGroup').length,
          1,
          '칸을 시작할 때 한 번만 잠가야 한다',
        );

        // 사용자가 잠금을 푼 뒤 같은 칸에 탭이 더 열려도 다시 잠그지 않는다
        h.groups[1].locked = false;
        await ChatPanel.open({ sessionId: 's3', harness: 'agy', title: 'Sub3', preserveFocus: false });
        assert.equal(h.groups[1].locked, false);
        assert.equal(h.commandLog.filter((c) => c.cmd === 'workbench.action.lockEditorGroup').length, 1);
      } finally {
        await h.cleanup();
      }
    });

    it('새 칸 만들기가 실패하면 초점 칸에 열고 잠그지 않는다', async () => {
      const h = setupHost();
      try {
        h.addFileTab(1, 'a.ts');
        h.setFailNewGroup(true);
        const opened = await ChatPanel.open({ sessionId: 's1', harness: 'claude', title: 'Main', preserveFocus: false });
        assert.ok(opened);
        assert.equal(h.groups.length, 1);
        assert.equal(h.groups[0].locked, false);
        assert.deepEqual(
          h.groups[0].tabs.map((t) => t.label),
          ['a.ts', 'Main'],
        );
      } finally {
        await h.cleanup();
      }
    });

    it('서브 탭은 보던 Ergane 탭 뒤에 열리며 포커스를 유지하고, 가려진 동안에도 보던 탭 크기로 바로 붙는다', async () => {
      const h = setupHost();
      try {
        // 빈 칸 하나에서 메인 세션을 시작하면 그 칸을 잠그고, 웹뷰가 크기와 포커스를 알린다
        const main = await ChatPanel.open({ sessionId: 'm1', harness: 'claude', title: 'Main', preserveFocus: false });
        assert.ok(main);
        assert.equal(h.groups[0].locked, true);
        const mainPanel = h.createdPanels[0];
        mainPanel.sendFromWebview({ type: 'ready', cols: 112, rows: 38, measured: true });
        mainPanel.sendFromWebview({ type: 'focus', focused: true });
        await flush();

        // 웹뷰 포커스를 쥔 메인 탭 위로 서브 탭이 열리면 메인 탭을 preserveFocus=false로 다시 앞으로 돌려 포커스를 지킨다
        const sub1 = await ChatPanel.open({ sessionId: 'sub1', harness: 'codex', title: 'Sub1', preserveFocus: true });
        assert.ok(sub1);
        assert.equal(h.groups[0].activeTab?.label, 'Main');
        assert.deepEqual(mainPanel.reveals.at(-1), { column: undefined, preserveFocus: false });

        // 서브 탭의 웹뷰가 아직 ready를 보내지 않았어도 같은 칸의 크기(112×38)로 이미 core에 붙어 있어야 한다(0 크기 방지)
        const sub1Open = h.core.sent('session.open').find((c) => c.params.sessionId === 'sub1');
        assert.deepEqual(sub1Open?.params, { sessionId: 'sub1', cols: 112, rows: 38 });

        // 다른 칸(파일 칸)에 포커스가 있을 때 서브 탭이 열리면 메인 탭을 앞으로 돌리되 포커스는 뺏지 않는다(preserveFocus=true)
        mainPanel.sendFromWebview({ type: 'focus', focused: false });
        await vscode.commands.executeCommand('workbench.action.newGroupRight');
        h.addFileTab(2, 'b.ts');
        assert.equal(h.groups[1].isActive, true);

        await ChatPanel.open({ sessionId: 'sub2', harness: 'agy', title: 'Sub2', preserveFocus: true });
        assert.equal(h.groups[0].activeTab?.label, 'Main');
        assert.equal(h.groups[1].isActive, true, '파일 칸 포커스를 뺏으면 안 된다');
        assert.deepEqual(mainPanel.reveals.at(-1), { column: undefined, preserveFocus: true });

        // 세션 칸에서 파일을 보고 있었으면 서브 탭이 열려도 그 파일이 앞에 남는다
        h.addFileTab(1, 'c.ts');
        await ChatPanel.open({ sessionId: 'sub3', harness: 'claude', title: 'Sub3', preserveFocus: true });
        assert.equal(h.groups[0].activeTab?.label, 'c.ts');
        assert.equal(h.groups[1].isActive, true);
      } finally {
        await h.cleanup();
      }
    });

    it('닫기 확인 중 취소하면 잠금을 유지하고, 닫기로 확정되어 파일 탭만 남으면 그 파일 URI로 잠금을 푼다', async () => {
      const h = setupHost();
      try {
        h.addFileTab(1, 'a.ts');
        await ChatPanel.open({ sessionId: 's1', harness: 'claude', title: 'Work', preserveFocus: false });
        const chatPanel = h.createdPanels[0];
        chatPanel.sendFromWebview({ type: 'ready', cols: 100, rows: 30, measured: true });
        await flush();

        // 잠긴 2번 칸에 사용자가 파일 b.ts를 함께 두었다
        h.addFileTab(2, 'b.ts', false);
        assert.equal(h.groups[1].locked, true);
        h.core.replies['session.closePlan'] = () => ({ working: true, otherViewers: 0 });

        // 1) 닫기 확인 창에서 취소를 고르면 onDidChangeTabs가 지나가도 잠금이 풀리면 안 된다
        let lockedWhileModalOpen = false;
        h.setWarningAnswer('cancel', () => {
          lockedWhileModalOpen = h.groups[1].locked;
        });
        chatPanel.dispose();
        for (let i = 0; i < 300 && !h.createdPanels[1]; i++) await sleep(10);

        assert.equal(lockedWhileModalOpen, true);
        assert.equal(h.groups[1].locked, true, '닫기를 취소했는데 잠금이 풀리면 안 된다');
        assert.equal(h.commandLog.filter((c) => c.cmd === 'workbench.action.unlockEditorGroup').length, 0);

        // 2) 되살아난 탭을 다시 닫고 닫기를 확정하면 남은 b.ts의 URI로 2번 칸의 잠금을 푼다
        const restoredPanel = h.createdPanels[1];
        assert.ok(restoredPanel);
        h.setWarningAnswer('close');
        restoredPanel.dispose();
        for (let i = 0; i < 300 && h.groups[1].locked; i++) await sleep(10);

        assert.equal(h.groups[1].locked, false);
        const unlocks = h.commandLog.filter((c) => c.cmd === 'workbench.action.unlockEditorGroup');
        assert.equal(unlocks.length, 1);
        assert.equal((unlocks[0].args[0] as { toString(): string }).toString(), 'file:///b.ts');
      } finally {
        await h.cleanup();
      }
    });
  });
});
