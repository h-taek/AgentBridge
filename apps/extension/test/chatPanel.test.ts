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
  });
});
