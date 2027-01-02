// core 연결 클라이언트 — 가짜 core(유닉스 소켓 서버)로 붙기·버전 교체·다시 붙기·시한을 본다(spec/03 2.1~2.3·7.3절).
import * as assert from 'assert';
import * as net from 'net';
import { randomUUID } from 'crypto';
import { mkdtempSync, rmSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import { CoreClient, CoreRequestError, type CoreClientOptions } from '../src/core/coreClient';
import { createCoreApi } from '../src/core/coreApi';
import { compareVersions, type SelfInstallOutcome, type ServeHandle } from '../src/core/coreInstall';

const OLD = '0.12.2';
const NEW = '0.13.0';
const NO_REPLY = Symbol('no-reply');

type Handler = (params: any, write: (msgs: object[]) => void, id: number) => unknown;

/** 가짜 core. hello 버전 판정, host.workspaces.set, core.replace(도는 세션 수 비교 뒤 내려가기)를 흉내 낸다. */
class FakeCore {
  readonly received: string[] = [];
  readonly handlers: Record<string, Handler> = {};
  running = 0;
  /** 메시지 규약 세대(spec/03 2.2절). */
  protocol = 1;
  /** 마지막으로 받은 hello 인자. */
  hello: { version: string; protocol: number; appVersion?: string } | null = null;
  closing = false;
  /** 내려가는 중에 받은 요청의 closing 오류에 싣는 이유(core가 `error.data.reason`으로 준다). */
  closeReason: 'replace' | 'idle' | undefined;
  /** search.query에 이 원문을 그대로 답한다(줄 상한·쪼개진 글자 시험용). */
  rawReply: ((id: number) => string) | null = null;
  /** rawReply를 이 바이트 자리에서 두 번에 나눠 쓴다. */
  splitAt: ((buf: Buffer) => number) | null = null;
  stopped = false;
  private readonly server: net.Server;
  private readonly conns = new Set<net.Socket>();
  private readonly hosts = new Set<net.Socket>();
  readonly listening: Promise<void>;
  private readonly sock: string;
  readonly version: string;

  constructor(sock: string, version: string) {
    this.sock = sock;
    this.version = version;
    this.server = net.createServer((c) => this.accept(c));
    this.listening = new Promise((r) => this.server.listen(sock, () => r()));
  }

  emit(method: string, params?: unknown): void {
    const line = JSON.stringify({ jsonrpc: '2.0', method, ...(params === undefined ? {} : { params }) }) + '\n';
    for (const c of this.hosts) c.write(line);
  }

  /** core.replace 뒤나 마지막 화면이 떠났을 때처럼 내려간다. */
  shutdown(): void {
    if (this.stopped) return;
    this.closing = true;
    this.server.close();
    for (const c of this.conns) c.destroy();
    if (process.platform !== 'win32') rmSync(this.sock, { force: true });
    this.stopped = true;
  }

  private accept(c: net.Socket): void {
    this.conns.add(c);
    c.on('close', () => {
      this.conns.delete(c);
      this.hosts.delete(c);
    });
    let buf = '';
    c.on('data', (d) => {
      buf += d.toString('utf8');
      let i: number;
      while ((i = buf.indexOf('\n')) >= 0) {
        const msg = JSON.parse(buf.slice(0, i));
        buf = buf.slice(i + 1);
        this.handle(c, msg);
      }
    });
  }

  private handle(c: net.Socket, msg: { id: number; method: string; params: any }): void {
    this.received.push(msg.method);
    const write = (msgs: object[]): void => {
      c.write(msgs.map((m) => JSON.stringify(m) + '\n').join(''));
    };
    const ok = (result: unknown) => write([{ jsonrpc: '2.0', id: msg.id, result }]);
    const err = (data: object) => write([{ jsonrpc: '2.0', id: msg.id, error: { code: -32000, message: 'fake', data } }]);
    if (this.closing) return err({ kind: 'closing', reason: this.closeReason });
    if (msg.method === 'search.query' && this.rawReply) {
      const buf = Buffer.from(this.rawReply(msg.id), 'utf8');
      const at = this.splitAt ? this.splitAt(buf) : buf.length;
      c.write(buf.subarray(0, at));
      if (at < buf.length) setTimeout(() => c.write(buf.subarray(at)), 20);
      return;
    }
    const h = this.handlers[msg.method];
    if (h) {
      const r = h(msg.params, write, msg.id);
      if (r !== NO_REPLY) ok(r);
      return;
    }
    if (msg.method === 'hello') {
      this.hello = msg.params;
      // 화면이 더 새것이거나 세대가 다르면 거절, 같거나 옛것이고 세대가 같으면 붙인다(spec/03 5.2절).
      if (compareVersions(msg.params.version, this.version) > 0 || msg.params.protocol !== this.protocol) {
        return err({ kind: 'version-mismatch', coreVersion: this.version, runningSessions: this.running });
      }
      this.hosts.add(c);
      return ok({ coreVersion: this.version, protocol: 1, hostId: `h${this.hosts.size}`, scratchpadPath: '/ab/scratchpad', runningSessions: this.running });
    }
    if (msg.method === 'core.replace') {
      if (msg.params.expectedSessions !== this.running) return err({ kind: 'sessions-changed', runningSessions: this.running });
      ok({});
      this.emit('core.closing', { reason: 'replace' });
      this.closing = true;
      this.closeReason = 'replace';
      setTimeout(() => this.shutdown(), 30); // 도는 PTY를 끝내는 시간
      return;
    }
    if (msg.method === 'host.workspaces.set') {
      return ok({ workspaces: msg.params.workspaces.map((path: string) => ({ path, workspaceId: 'ws-1' })) });
    }
    ok({});
  }
}

/** 설치본·잠금을 흉내 낸 기기 하나. 도는 core가 잠금을 쥔다(spec/03 12.1절). */
class Machine {
  installedVersion: string;
  installs = 0;
  spawns = 0;
  coresStarted = 0;
  core: FakeCore | null = null;
  spawnOverride: (() => ServeHandle | null) | null = null;

  readonly sock: string;

  constructor(sock: string, installed: string) {
    this.sock = sock;
    this.installedVersion = installed;
  }

  private get coreUp(): boolean {
    return this.core !== null && !this.core.stopped;
  }

  async startCore(version: string): Promise<FakeCore> {
    this.core = new FakeCore(this.sock, version);
    this.coresStarted++;
    await this.core.listening;
    return this.core;
  }

  options(version: string): Pick<CoreClientOptions, 'install' | 'spawnServe'> {
    return {
      install: async (): Promise<SelfInstallOutcome> => {
        if (this.coreUp) return 'core-running';
        if (this.installedVersion === version) return 'unchanged';
        if (this.installedVersion > version) return 'newer-installed';
        this.installs++;
        this.installedVersion = version;
        return 'installed';
      },
      spawnServe: (): ServeHandle => {
        this.spawns++;
        const o = this.spawnOverride?.();
        if (o) return o;
        if (this.coreUp) return { exited: Promise.resolve() }; // 잠금을 못 잡아 바로 끝남
        void this.startCore(this.installedVersion);
        return { exited: new Promise(() => {}) };
      },
    };
  }
}

const TIMING = { retryMs: 10, connectLimitMs: 3000, respawnDelayMs: 50, coreRunningRetryMs: 50, requestTimeoutMs: 3000, handoverLimitMs: 200 };

async function waitFor(cond: () => boolean, what: string, ms = 3000): Promise<void> {
  const end = Date.now() + ms;
  while (!cond()) {
    if (Date.now() > end) throw new Error(`기다림 시한: ${what}`);
    await new Promise((r) => setTimeout(r, 5));
  }
}

describe('coreClient', () => {
  let dir: string;
  let sock: string;
  let machine: Machine;
  const clients: CoreClient[] = [];
  const cores: FakeCore[] = [];

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), 'abcc-'));
    sock = process.platform === 'win32' ? `\\\\.\\pipe\\ergane-test-${randomUUID()}` : join(dir, 'core.sock');
  });

  afterEach(() => {
    for (const c of clients.splice(0)) c.dispose();
    for (const c of cores.splice(0)) c.shutdown();
    machine?.core?.shutdown();
    rmSync(dir, { recursive: true, force: true });
  });

  function client(version: string, extra: Partial<CoreClientOptions> = {}) {
    const calls = { confirm: [] as number[], updateNeeded: [] as (string | null)[], failed: [] as Error[], install: 0, spawn: 0 };
    const m = machine.options(version);
    const c = new CoreClient({
      sockPath: sock,
      app: 'vscode',
      appVersion: '1.2.3',
      install: () => {
        calls.install++;
        return m.install();
      },
      spawnServe: () => {
        calls.spawn++;
        return m.spawnServe();
      },
      confirmReplace: async (n) => {
        calls.confirm.push(n);
        return true;
      },
      updateNeeded: (v) => calls.updateNeeded.push(v),
      oldWindows: () => undefined,
      failed: (e) => calls.failed.push(e),
      timing: TIMING,
      ...extra,
    });
    c.setWorkspaces(['/w/project']);
    clients.push(c);
    return { c, calls };
  }

  async function oldCore(running: number): Promise<FakeCore> {
    const core = await machine.startCore(OLD);
    core.running = running;
    return core;
  }

  it('core가 없으면 설치 뒤 띄우고, 띄운 serve가 바로 끝나면 다시 띄워 붙는다', async () => {
    machine = new Machine(sock, OLD);
    let first = true;
    machine.spawnOverride = () => {
      if (!first) return null;
      first = false;
      return { exited: Promise.resolve() }; // 다른 설치가 잠금을 쥐고 있던 경우
    };
    const { c } = client(NEW);
    const pinged = c.request('core.ping', {});
    c.start(NEW);
    await pinged;
    assert.strictEqual(c.state, 'ready');
    assert.strictEqual(machine.installs, 1);
    assert.strictEqual(machine.spawns, 2);
    assert.deepStrictEqual(c.workspaces(), [{ path: '/w/project', workspaceId: 'ws-1' }]);
    assert.deepStrictEqual(machine.core!.received, ['hello', 'host.workspaces.set', 'core.ping']);
  });

  // 잡는 결함: 폴더 없는 창이 core가 알려 준 '폴더 없음' 폴더를 등록하지 않아, 그 창에서 세션을 열지 못한다(spec/02 2.9절).
  it('폴더 없는 창은 hello가 준 scratchpad를 워크스페이스로 알린다', async () => {
    machine = new Machine(sock, NEW);
    await machine.startCore(NEW);
    const { c } = client(NEW);
    c.setWorkspaces('scratchpad');
    const pinged = c.request('core.ping', {});
    c.start(NEW);
    await pinged;
    assert.deepStrictEqual(c.workspaces(), [{ path: '/ab/scratchpad', workspaceId: 'ws-1' }]);
    assert.strictEqual(c.scratchpadPath(), '/ab/scratchpad');
  });

  it('옛 core에 도는 세션이 없으면 묻지 않고 바꾼다', async () => {
    machine = new Machine(sock, OLD);
    const old = await oldCore(0);
    const { c, calls } = client(NEW);
    c.start(NEW);
    await waitFor(() => c.state === 'ready', 'ready');
    assert.deepStrictEqual(calls.confirm, []);
    assert.ok(old.received.includes('core.replace'));
    assert.strictEqual(machine.core!.version, NEW);
    assert.strictEqual(machine.installs, 1);
  });

  it('도는 세션이 있으면 묻고, 그사이 수가 바뀌면 새 수로 다시 묻는다', async () => {
    machine = new Machine(sock, OLD);
    const old = await oldCore(1);
    const { c, calls } = client(NEW, {
      confirmReplace: async (n) => {
        calls.confirm.push(n);
        if (n === 1) old.running = 2; // 질문 창이 떠 있는 사이 세션이 하나 더 떴다
        return true;
      },
    });
    c.start(NEW);
    await waitFor(() => c.state === 'ready', 'ready');
    assert.deepStrictEqual(calls.confirm, [1, 2]);
    assert.strictEqual(machine.core!.version, NEW);
  });

  it('교체를 미루면 붙지 않고 기다리다가, 옛 core가 내려가면 다시 시도해 붙는다', async () => {
    machine = new Machine(sock, OLD);
    const old = await oldCore(2);
    const { c, calls } = client(NEW, {
      confirmReplace: async (n) => {
        calls.confirm.push(n);
        return false;
      },
    });
    c.start(NEW);
    const pinged = c.request('core.ping', {});
    await waitFor(() => c.state === 'waiting' && calls.confirm.length === 1, '질문');
    await new Promise((r) => setTimeout(r, 100));
    assert.strictEqual(c.state, 'waiting');
    assert.ok(!old.received.includes('core.replace'));

    old.shutdown(); // 옛 창이 모두 닫혀 옛 core가 내려갔다
    await pinged;
    assert.strictEqual(machine.core!.version, NEW);
    assert.ok(machine.core!.received.includes('core.ping'));
    assert.deepStrictEqual(calls.confirm, [2]);
  });

  for (const [title, mine, theirs] of [
    ['semver', OLD, NEW],
    ['같은 semver의 개발 빌드 시각', '0.13.0+dev.20261216100000000.ab12', '0.13.0+dev.20261216110000000.cd34'],
  ] as const) {
    // 잡는 결함: 세대가 다른 새 core를 옛 화면이 내리거나 그대로 쓴다.
    it(`화면이 세대가 다른 더 새 core를 만나면 core를 내리지 않고 업데이트를 안내한다 (${title})`, async () => {
      machine = new Machine(sock, theirs);
      const core = await machine.startCore(theirs);
      core.protocol = 2;
      const { c, calls } = client(mine);
      c.start(mine);
      await waitFor(() => calls.updateNeeded.length === 1, '업데이트 안내');
      assert.deepStrictEqual(calls.updateNeeded, [theirs]);
      assert.ok(!core.received.includes('core.replace'));
      await assert.rejects(c.request('core.ping', {}), (e: CoreRequestError) => e.kind === 'unavailable');

      // 안내한 뒤에도 지켜보다가, 그 core가 내려가면 창을 다시 열지 않고 붙는다(spec/03 2.2절).
      core.shutdown();
      await waitFor(() => c.state === 'ready', 'ready');
    });
  }

  // 잡는 결함: 창을 닫았다가 바로 열어 아직 내려가지 않은 옛 core를 만나면, 끝나는 중인 세션을 두고 교체를 묻거나
  // 업데이트 안내를 띄운다(spec/03 2.2절).
  it('앞 세션이 끝나는 중인 옛 core는 묻지 않고 바꾼다', async () => {
    machine = new Machine(sock, OLD);
    const old = await oldCore(1);
    const { c, calls } = client(NEW);
    c.start(NEW);
    await waitFor(() => old.received.includes('hello'), '옛 core를 만남');
    old.running = 0;
    await waitFor(() => c.state === 'ready', 'ready');
    assert.deepStrictEqual(calls.confirm, []);
    assert.strictEqual(machine.core!.version, NEW);
  });

  it('곧 내려가는 세대가 다른 새 core는 안내하지 않고 붙는다', async () => {
    machine = new Machine(sock, NEW);
    const core = await machine.startCore(NEW);
    core.protocol = 2;
    const { c, calls } = client(OLD);
    c.start(OLD);
    await waitFor(() => core.received.includes('hello'), '새 core를 만남');
    core.shutdown();
    await waitFor(() => c.state === 'ready', 'ready');
    assert.deepStrictEqual(calls.updateNeeded, []);
  });

  // 잡는 결함: 설치본의 세대가 달라 붙을 수 없는데, 그 core가 내려갈 때마다 다시 띄우기를 끝없이 되풀이한다.
  it('띄운 설치본에 붙을 수 없으면 한 번만 띄우고 안내한다', async () => {
    machine = new Machine(sock, NEW);
    let exit = () => {};
    machine.spawnOverride = () => {
      void machine.startCore(NEW);
      machine.core!.protocol = 2;
      return { exited: new Promise<void>((r) => (exit = r)) };
    };
    const { c, calls } = client(OLD);
    c.start(OLD);
    await waitFor(() => calls.updateNeeded.length === 1, '업데이트 안내');
    machine.core!.shutdown(); // 붙은 화면이 없어 띄운 core가 내려간다
    exit();
    await new Promise((r) => setTimeout(r, 500));
    assert.strictEqual(calls.spawn, 1);
  });

  // 잡는 결함: 같은 세대의 더 새 core를 옛 화면이 쓰지 못하거나 내린다(spec/03 2.2절), 제품 버전을 hello에 싣지 않는다.
  it('화면이 같은 세대의 더 새 core를 만나면 그대로 붙고 hello에 제품 버전을 싣는다', async () => {
    machine = new Machine(sock, NEW);
    const core = await machine.startCore(NEW);
    const { c, calls } = client(OLD);
    c.start(OLD);
    await c.request('core.ping', {});
    assert.strictEqual(c.state, 'ready');
    assert.deepStrictEqual(calls.updateNeeded, []);
    assert.ok(!core.received.includes('core.replace'));
    assert.strictEqual(core.hello?.appVersion, '1.2.3');
  });

  // 잡는 결함: core가 내려가 있고 설치본이 더 새것일 때 옛 화면이 업데이트 안내에서 멈춘다(spec/03 12.1절).
  it('설치본이 더 새것이면 업데이트 안내 대신 설치본으로 core를 띄워 붙는다', async () => {
    machine = new Machine(sock, NEW);
    const { c, calls } = client(OLD);
    c.start(OLD);
    await c.request('core.ping', {});
    assert.strictEqual(c.state, 'ready');
    assert.deepStrictEqual(calls.updateNeeded, []);
    assert.strictEqual(machine.installs, 0);
    assert.strictEqual(machine.core!.version, NEW);
  });

  it('끊기면 답을 못 받은 요청을 실패시키고, 다시 띄워 붙은 뒤에도 이벤트 구독이 이어진다', async () => {
    machine = new Machine(sock, NEW);
    const first = await machine.startCore(NEW);
    first.handlers['context.get'] = () => NO_REPLY;
    const { c } = client(NEW);
    const seen: string[] = [];
    c.on('sessions.changed', (p) => seen.push(p.workspaceId));
    const reconnects: boolean[] = [];
    c.onConnected((i) => reconnects.push(i.reconnect));
    c.start(NEW);
    await waitFor(() => c.state === 'ready', 'ready');

    const inflight = c.request('context.get', { workspaceId: 'ws-1' });
    await waitFor(() => first.received.includes('context.get'), 'context.get 도착');
    first.shutdown(); // core가 죽었다
    await assert.rejects(inflight, (e: CoreRequestError) => e.kind === 'disconnected');

    await waitFor(() => reconnects.length === 2, '다시 붙음');
    const second = machine.core!;
    assert.notStrictEqual(second, first);
    assert.deepStrictEqual(reconnects, [false, true]);
    assert.ok(second.received.includes('host.workspaces.set'));
    second.emit('sessions.changed', { workspaceId: 'ws-1' });
    await waitFor(() => seen.length === 1, '이벤트');
  });

  it('core의 통로 이름이 바뀌면 다시 읽어 새 core에 붙는다', async () => {
    machine = new Machine(sock, NEW);
    const first = await machine.startCore(NEW);
    let endpoint = sock;
    const { c } = client(NEW, { sockPath: () => endpoint });
    c.start(NEW);
    await waitFor(() => c.state === 'ready', '첫 연결');
    endpoint = process.platform === 'win32' ? `\\\\.\\pipe\\ergane-test-${randomUUID()}` : join(dir, 'next.sock');
    const second = new FakeCore(endpoint, NEW);
    cores.push(second);
    await second.listening;
    first.shutdown();
    await waitFor(() => second.received.includes('host.workspaces.set'), '새 통로로 재연결');
    await c.request('core.ping', {});
    assert.ok(second.received.includes('core.ping'));
  });

  it('알린 연결이 core.closing을 받거나 닫히면 onDisconnected를 한 번 부르고(같은 연결에 두 번 부르지 않는다), 다시 붙은 뒤에도 부른다', async () => {
    machine = new Machine(sock, NEW);
    const first = await machine.startCore(NEW);
    const { c } = client(NEW);
    const api = createCoreApi(c);
    const events: string[] = [];
    api.onConnected((i) => events.push(i.reconnect ? 'reconnect' : 'connect'));
    api.onDisconnected(() => events.push('lost'));
    c.start(NEW);
    await waitFor(() => events.length === 1, '붙음');

    first.emit('core.closing', { reason: 'idle' });
    await waitFor(() => events.length === 2, 'closing');
    first.shutdown();
    await waitFor(() => events.includes('reconnect'), '다시 붙음');
    assert.deepStrictEqual(events, ['connect', 'lost', 'reconnect']);

    machine.core!.shutdown();
    await waitFor(() => events.length === 4, '두 번째 연결이 닫힘');
    assert.deepStrictEqual(events.slice(0, 4), ['connect', 'lost', 'reconnect', 'lost']);
  });

  it('답이 없는 요청은 시한에 실패하고 연결은 그대로 쓴다', async () => {
    machine = new Machine(sock, NEW);
    const core = await machine.startCore(NEW);
    core.handlers['session.list'] = () => NO_REPLY;
    const { c } = client(NEW, { timing: { ...TIMING, requestTimeoutMs: 100 } });
    c.start(NEW);
    await waitFor(() => c.state === 'ready', 'ready');
    const started = Date.now();
    await assert.rejects(c.request('session.list', { workspaceId: 'ws-1' }), (e: CoreRequestError) => e.kind === 'timeout');
    assert.ok(Date.now() - started >= 90);
    await c.request('core.ping', {});
  });

  it('두 창이 동시에 옛 core를 바꾸면 설치는 한 번, 새 core 하나에 둘 다 붙는다', async () => {
    machine = new Machine(sock, OLD);
    const old = await oldCore(0);
    const a = client(NEW);
    const b = client(NEW);
    a.c.start(NEW);
    b.c.start(NEW);
    await waitFor(() => a.c.state === 'ready' && b.c.state === 'ready', '둘 다 ready');
    assert.ok(old.stopped);
    assert.strictEqual(machine.installs, 1);
    assert.strictEqual(machine.coresStarted, 2); // 옛 core + 새 core 하나
    assert.strictEqual(machine.core!.received.filter((m) => m === 'hello').length, 2);
    assert.ok(a.calls.spawn <= 1 && b.calls.spawn <= 1, `serve 띄우기 ${a.calls.spawn}·${b.calls.spawn}번`);
  });

  it('resync를 받은 세션의 출력은 session.open 답까지 버리고, 답 바로 뒤 출력은 snapshot 다음에 넘긴다', async () => {
    machine = new Machine(sock, NEW);
    const core = await machine.startCore(NEW);
    // core는 snapshot 답을 보낸 순간부터 출력을 다시 보낸다 — 답과 다음 출력이 한 번에 온다.
    core.handlers['session.open'] = (p, write, id) => {
      write([
        { jsonrpc: '2.0', id, result: { snapshot: { seq: 5, dataBase64: '' }, cols: 80, rows: 24, running: true } },
        { jsonrpc: '2.0', method: 'session.output', params: { sessionId: p.sessionId, seq: 6, dataBase64: '' } },
      ]);
      return NO_REPLY;
    };
    const { c } = client(NEW);
    const api = createCoreApi(c);
    const log: string[] = [];
    api.on('session.output', (p) => log.push(`${p.sessionId}#${p.seq}`));
    c.start(NEW);
    await waitFor(() => c.state === 'ready', 'ready');

    core.emit('session.resync', { sessionId: 's1' });
    core.emit('session.output', { sessionId: 's1', seq: 4, dataBase64: '' });
    core.emit('session.output', { sessionId: 's2', seq: 9, dataBase64: '' });
    await waitFor(() => log.length === 1, '다른 세션 출력');
    await api.session.open({ sessionId: 's1', cols: 80, rows: 24 }, { onSnapshot: (r) => log.push(`snapshot#${r.snapshot.seq}`) });
    await waitFor(() => log.length === 3, '답 뒤 출력');
    assert.deepStrictEqual(log, ['s2#9', 'snapshot#5', 's1#6']);
  });

  // ─── 검토 라운드 1 ───

  it('교체로 내려간 core를 본 옛 창은 설치·띄우기 없이 다시 붙어 보고, 같은 세대 새 core면 그대로 붙는다', async () => {
    machine = new Machine(sock, OLD);
    await oldCore(0);
    const oldWin = client(OLD);
    oldWin.c.start(OLD);
    await waitFor(() => oldWin.c.state === 'ready', '옛 창 ready');
    const newWin = client(NEW);
    newWin.c.start(NEW);
    await waitFor(() => newWin.c.state === 'ready' && machine.coresStarted === 2, '교체');
    await waitFor(() => oldWin.c.state === 'ready' && machine.core!.received.filter((m) => m === 'hello').length === 2, '옛 창이 새 core에 붙음');
    assert.deepStrictEqual(oldWin.calls.updateNeeded, []);
    assert.strictEqual(oldWin.calls.install, 0);
    assert.strictEqual(oldWin.calls.spawn, 0);
    assert.strictEqual(machine.coresStarted, 2);
  });

  it('교체 알림 뒤 새 core가 한도 안에 뜨지 않으면 그때 일반 복구로 띄운다', async () => {
    machine = new Machine(sock, NEW);
    const core = await machine.startCore(NEW);
    const { c, calls } = client(NEW, { timing: { ...TIMING, connectLimitMs: 300 } });
    c.start(NEW);
    await waitFor(() => c.state === 'ready', 'ready');
    core.emit('core.closing', { reason: 'replace' });
    await new Promise((r) => setTimeout(r, 20));
    core.shutdown();
    await new Promise((r) => setTimeout(r, 150));
    assert.strictEqual(calls.install, 0);
    await waitFor(() => c.state === 'ready' && machine.core !== core, '일반 복구');
    assert.strictEqual(calls.install, 1);
  });

  it('교체 질문이 떠 있는 사이 다른 창이 교체를 끝내면 답을 기다리지 않고 새 core에 붙는다', async () => {
    machine = new Machine(sock, OLD);
    const old = await oldCore(1);
    const { c, calls } = client(NEW, {
      confirmReplace: (n) => {
        calls.confirm.push(n);
        return new Promise<boolean>(() => {}); // 모달은 닫히지 않는다
      },
    });
    c.start(NEW);
    await waitFor(() => calls.confirm.length === 1, '질문');
    machine.installedVersion = NEW; // 다른 창이 설치하고 옛 core를 내린 뒤 새 core를 띄웠다
    old.shutdown();
    await machine.startCore(NEW);
    await waitFor(() => c.state === 'ready', '새 core에 붙음');
    assert.deepStrictEqual(calls.confirm, [1]);
  });

  it('core.replace가 영구 오류면 다시 묻는 고리를 돌지 않고 실패로 끝낸다', async () => {
    machine = new Machine(sock, OLD);
    const old = await oldCore(0);
    old.handlers['core.replace'] = (_p, write, id) => {
      write([{ jsonrpc: '2.0', id, error: { code: -32000, message: 'bad', data: { kind: 'invalid' } } }]);
      return NO_REPLY;
    };
    const { c, calls } = client(NEW);
    c.start(NEW);
    await waitFor(() => calls.failed.length === 1, '실패');
    await new Promise((r) => setTimeout(r, 100));
    assert.strictEqual(old.received.filter((m) => m === 'core.replace').length, 1);
    assert.strictEqual(c.state, 'failed');
  });

  it('hello에 답이 없으면 시한 뒤 소켓을 닫고 다시 붙는다', async () => {
    machine = new Machine(sock, NEW);
    const core = await machine.startCore(NEW);
    core.handlers['hello'] = () => NO_REPLY;
    const { c } = client(NEW, { timing: { ...TIMING, requestTimeoutMs: 100 } });
    c.start(NEW);
    await waitFor(() => core.received.includes('hello'), '첫 hello');
    delete core.handlers['hello'];
    await waitFor(() => c.state === 'ready', 'ready');
    assert.ok(core.received.filter((m) => m === 'hello').length >= 2);
  });

  it('시한을 넘긴 session.open의 늦은 답은 snapshot을 넘기지 않고 출력을 막으며, 다시 연 답에서 연다', async () => {
    machine = new Machine(sock, NEW);
    const core = await machine.startCore(NEW);
    let opens = 0;
    core.handlers['session.open'] = (p, write, id) => {
      const seq = ++opens === 1 ? 5 : 7;
      const send = () =>
        write([
          { jsonrpc: '2.0', id, result: { snapshot: { seq, dataBase64: '' }, cols: 80, rows: 24, running: true } },
          { jsonrpc: '2.0', method: 'session.output', params: { sessionId: p.sessionId, seq: seq + 1, dataBase64: '' } },
        ]);
      if (opens === 1) setTimeout(send, 150);
      else send();
      return NO_REPLY;
    };
    const { c } = client(NEW, { timing: { ...TIMING, requestTimeoutMs: 100, slowRequestTimeoutMs: 100 } });
    const api = createCoreApi(c);
    const log: string[] = [];
    api.on('session.output', (p) => log.push(`${p.sessionId}#${p.seq}`));
    const onSnapshot = (r: { snapshot: { seq: number } }) => log.push(`snapshot#${r.snapshot.seq}`);
    c.start(NEW);
    await waitFor(() => c.state === 'ready', 'ready');

    await assert.rejects(api.session.open({ sessionId: 's1', cols: 80, rows: 24 }, { onSnapshot }), (e: CoreRequestError) => e.kind === 'timeout');
    await new Promise((r) => setTimeout(r, 120)); // 늦은 답과 그 뒤 출력이 온다
    assert.deepStrictEqual(log, []);
    await api.session.open({ sessionId: 's1', cols: 80, rows: 24 }, { onSnapshot });
    await waitFor(() => log.length === 2, '다시 연 뒤 출력');
    assert.deepStrictEqual(log, ['snapshot#7', 's1#8']);
  });

  // 잡는 결함: 옛 창이 남은 동안 core를 띄워 빈 저장소로 시작하거나, 안내를 되풀이하거나, 창이 없어져도 붙지 않거나 안내가 남는다.
  it('옛 이름의 창이 남아 있으면 한 번만 알리고, 없어지면 안내를 닫고 이어서 붙는다', async () => {
    machine = new Machine(sock, NEW);
    let left = 3;
    const ready = machine.options(NEW).install;
    const told: string[] = [];
    const { c, calls } = client(NEW, {
      install: () => (left-- > 0 ? Promise.resolve('old-windows') : ready()),
      oldWindows: (gone) => {
        told.push('안내');
        void gone.then(() => told.push('닫음'));
      },
    });
    c.start(NEW);
    await waitFor(() => left <= 0, '세 번 시도');
    assert.deepStrictEqual(told, ['안내']);
    assert.strictEqual(calls.spawn, 0);
    await waitFor(() => c.state === 'ready', 'ready');
    assert.deepStrictEqual(told, ['안내', '닫음']);
  });

  it('붙는 중 dispose하면 재시도 타이머를 남기지 않는다', async () => {
    machine = new Machine(sock, NEW);
    let installs = 0;
    const timers = () => process.getActiveResourcesInfo().filter((r) => r === 'Timeout').length;
    await new Promise((r) => setTimeout(r, 100)); // 앞 시험이 남긴 짧은 타이머가 끝나길 기다린다
    const before = timers();
    const { c } = client(NEW, {
      install: async () => {
        installs++;
        return 'core-running';
      },
      timing: { ...TIMING, coreRunningRetryMs: 60_000 },
    });
    c.start(NEW);
    await waitFor(() => installs === 1, '설치 시도');
    await new Promise((r) => setTimeout(r, 10));
    c.dispose();
    await new Promise((r) => setImmediate(r));
    assert.strictEqual(timers(), before);
  });

  it('받는 줄은 16MiB까지 받고, 넘는 줄은 끝났든 덜 왔든 넘는 즉시 연결을 닫는다', async () => {
    const MAX = 16 * 1024 * 1024;
    machine = new Machine(sock, NEW);
    const core = await machine.startCore(NEW);
    // 개행을 뺀 길이가 len 바이트인 답 줄
    const line = (id: number, len: number) => {
      const empty = JSON.stringify({ jsonrpc: '2.0', id, result: { pad: '' } });
      return JSON.stringify({ jsonrpc: '2.0', id, result: { pad: 'x'.repeat(len - empty.length) } });
    };
    const { c } = client(NEW);
    c.start(NEW);
    await waitFor(() => c.state === 'ready', 'ready');
    const query = () => c.request('search.query', { text: 'a', workspaceIds: [] });

    core.rawReply = (id) => line(id, MAX) + '\n';
    await query();

    core.rawReply = (id) => line(id, MAX + 1) + '\n';
    await assert.rejects(query(), (e: CoreRequestError) => e.kind === 'disconnected');
    await waitFor(() => c.state === 'ready', '다시 붙음');

    core.rawReply = (id) => line(id, MAX + 1); // 개행 없이 상한 + 1바이트
    await assert.rejects(query(), (e: CoreRequestError) => e.kind === 'disconnected');
  });

  it('줄이 UTF-8 글자 가운데서 쪼개져 와도 그대로 읽는다', async () => {
    machine = new Machine(sock, NEW);
    const core = await machine.startCore(NEW);
    const { c } = client(NEW);
    c.start(NEW);
    await waitFor(() => c.state === 'ready', 'ready');
    core.rawReply = (id) => JSON.stringify({ jsonrpc: '2.0', id, result: { t: '한글' } }) + '\n';
    core.splitAt = (buf) => buf.indexOf(Buffer.from('한')) + 1;
    const r = (await c.request('search.query', { text: 'a', workspaceIds: [] })) as unknown as { t: string };
    assert.strictEqual(r.t, '한글');
  });

  it('onSnapshot·이벤트 처리기가 던져도 같은 덩어리의 뒤 줄을 잃지 않고, 그 세션 출력은 막는다', async () => {
    machine = new Machine(sock, NEW);
    const core = await machine.startCore(NEW);
    let pingId = -1;
    core.handlers['core.ping'] = (_p, _w, id) => {
      pingId = id;
      return NO_REPLY;
    };
    let opens = 0;
    core.handlers['session.open'] = (p, write, id) => {
      opens++;
      write([
        { jsonrpc: '2.0', id, result: { snapshot: { seq: 5, dataBase64: '' }, cols: 80, rows: 24, running: true } },
        { jsonrpc: '2.0', method: 'sessions.changed', params: { workspaceId: 'ws-1' } },
        { jsonrpc: '2.0', method: 'session.output', params: { sessionId: p.sessionId, seq: 6, dataBase64: '' } },
        ...(opens === 1 ? [{ jsonrpc: '2.0', id: pingId, result: {} }] : []),
      ]);
      return NO_REPLY;
    };
    const { c } = client(NEW);
    const api = createCoreApi(c);
    const log: string[] = [];
    api.on('sessions.changed', () => {
      throw new Error('처리기 고장');
    });
    api.on('sessions.changed', () => log.push('changed'));
    api.on('session.output', (p) => log.push(`${p.sessionId}#${p.seq}`));
    c.start(NEW);
    await waitFor(() => c.state === 'ready', 'ready');

    const ping = c.request('core.ping', {});
    await waitFor(() => pingId >= 0, 'ping 도착');
    let throwIt = true;
    const onSnapshot = () => {
      if (throwIt) throw new Error('그리기 고장');
      log.push('snapshot');
    };
    await assert.rejects(api.session.open({ sessionId: 's1', cols: 80, rows: 24 }, { onSnapshot }));
    await ping;
    assert.deepStrictEqual(log, ['changed']);
    throwIt = false;
    await api.session.open({ sessionId: 's1', cols: 80, rows: 24 }, { onSnapshot });
    await waitFor(() => log.length === 4, '다시 연 뒤');
    assert.deepStrictEqual(log, ['changed', 'snapshot', 'changed', 's1#6']);
  });

  // ─── 검토 라운드 2 ───

  it('host.workspaces.set 답 전에 교체 알림을 받고 끊겨도 설치·띄우기 없이 새 core를 기다려 붙는다', async () => {
    machine = new Machine(sock, NEW);
    const old = await machine.startCore(NEW);
    old.handlers['host.workspaces.set'] = () => {
      old.emit('core.closing', { reason: 'replace' });
      setTimeout(() => old.shutdown(), 10);
      return NO_REPLY;
    };
    const { c, calls } = client(NEW, { timing: { ...TIMING, connectLimitMs: 1000 } });
    c.start(NEW);
    await waitFor(() => old.stopped, '옛 core 내려감');
    await new Promise((r) => setTimeout(r, 100));
    assert.strictEqual(calls.install, 0);
    assert.strictEqual(calls.spawn, 0);
    await machine.startCore(NEW); // 바꾸는 화면이 띄운 새 core
    await waitFor(() => c.state === 'ready', '새 core에 붙음');
    assert.strictEqual(calls.install, 0);
  });

  it('시한이 지난 뒤 처리되는 session.open 답은 타이머보다 먼저 와도 시한 실패이고 snapshot을 넘기지 않는다', async () => {
    machine = new Machine(sock, NEW);
    const core = await machine.startCore(NEW);
    core.handlers['session.open'] = (p, write, id) => {
      // 답을 쓴 뒤 이벤트 고리를 붙잡아, 답이 시한 타이머보다 먼저 읽히게 한다.
      setTimeout(() => {
        write([
          { jsonrpc: '2.0', id, result: { snapshot: { seq: 5, dataBase64: '' }, cols: 80, rows: 24, running: true } },
          { jsonrpc: '2.0', method: 'session.output', params: { sessionId: p.sessionId, seq: 6, dataBase64: '' } },
        ]);
        const end = Date.now() + 120;
        while (Date.now() < end) { /* 붙잡기 */ }
      }, 10);
      return NO_REPLY;
    };
    const { c } = client(NEW, { timing: { ...TIMING, requestTimeoutMs: 60, slowRequestTimeoutMs: 60 } });
    const api = createCoreApi(c);
    const log: string[] = [];
    api.on('session.output', (p) => log.push(`${p.sessionId}#${p.seq}`));
    c.start(NEW);
    await waitFor(() => c.state === 'ready', 'ready');
    await assert.rejects(
      api.session.open({ sessionId: 's1', cols: 80, rows: 24 }, { onSnapshot: () => log.push('snapshot') }),
      (e: CoreRequestError) => e.kind === 'timeout',
    );
    await new Promise((r) => setTimeout(r, 20));
    assert.deepStrictEqual(log, []);
  });

  it('기동 한도를 넘겨도 이 화면이 띄운 serve가 살아 있으면 다시 시도할 때 또 띄우지 않는다', async () => {
    machine = new Machine(sock, NEW);
    let exit: () => void = () => {};
    machine.spawnOverride = () => ({ exited: new Promise<void>((r) => { exit = r; }) }); // 떴지만 소켓을 아직 못 연 serve
    const { c, calls } = client(NEW, { timing: { ...TIMING, connectLimitMs: 100, requestTimeoutMs: 300 } });
    c.start(NEW);
    await waitFor(() => calls.failed.length === 1, '첫 실패');
    await assert.rejects(c.request('core.ping', {})); // 다음 요청이 다시 붙기를 시작한다
    assert.strictEqual(calls.spawn, 1);
    exit(); // 그 serve가 끝나면 다음 시도는 새로 띄운다
    machine.spawnOverride = null;
    await c.request('core.ping', {});
    assert.strictEqual(calls.spawn, 2);
  });

  // ─── 검토 라운드 3 ───

  for (const how of ['closing 답', '교체 알림 뒤 성공 답'] as const) {
    it(`준비 중 core가 내려가면(${how}) ready로 공개하지 않고 대기 요청도 보내지 않은 채 새 core를 기다린다`, async () => {
      machine = new Machine(sock, NEW);
      const old = await machine.startCore(NEW);
      old.handlers['host.workspaces.set'] = (p, write, id) => {
        if (how === 'closing 답') {
          write([{ jsonrpc: '2.0', id, error: { code: -32000, message: 'closing', data: { kind: 'closing', reason: 'replace' } } }]);
        } else {
          old.emit('core.closing', { reason: 'replace' });
          write([{ jsonrpc: '2.0', id, result: { workspaces: p.workspaces.map((path: string) => ({ path, workspaceId: 'ws-1' })) } }]);
        }
        setTimeout(() => old.shutdown(), 30);
        return NO_REPLY;
      };
      const { c, calls } = client(NEW, { timing: { ...TIMING, connectLimitMs: 1000 } });
      const states: string[] = [];
      c.onConnected(() => states.push(c.state));
      const ping = c.request('core.ping', {});
      c.start(NEW);
      await waitFor(() => old.stopped, '옛 core 내려감');
      await new Promise((r) => setTimeout(r, 50));
      assert.deepStrictEqual(states, []);
      assert.ok(!old.received.includes('core.ping'));
      const fresh = await machine.startCore(NEW);
      await ping;
      assert.ok(fresh.received.includes('core.ping'));
      assert.strictEqual(calls.install, 0);
      assert.strictEqual(calls.spawn, 0);
    });
  }

  it('hello 답이 closing(replace)이면 다른 화면의 교체로 보고 설치·띄우기 없이 새 core를 기다려 붙는다', async () => {
    machine = new Machine(sock, NEW);
    const old = await machine.startCore(NEW);
    old.handlers['hello'] = (_p, write, id) => {
      write([{ jsonrpc: '2.0', id, error: { code: -32000, message: 'closing', data: { kind: 'closing', reason: 'replace' } } }]);
      setTimeout(() => old.shutdown(), 30);
      return NO_REPLY;
    };
    const { c, calls } = client(NEW, { timing: { ...TIMING, connectLimitMs: 1000 } });
    c.start(NEW);
    await waitFor(() => old.stopped, '옛 core 내려감');
    await new Promise((r) => setTimeout(r, 100));
    assert.strictEqual(calls.install, 0);
    assert.strictEqual(calls.spawn, 0);
    await machine.startCore(NEW); // 바꾸는 화면이 띄운 새 core
    await waitFor(() => c.state === 'ready', '새 core에 붙음');
    assert.strictEqual(calls.install, 0);
  });

  // 잡는 결함(G3-2): 두 화면이 동시에 옛 core를 바꾸려 할 때 늦은 화면의 `core.replace`가 closing(replace) 오류를 받으면 교체 대기로
  // 가지 않아, 먼저 바꾼 화면이 새 core를 띄우는 사이 설치·띄우기를 해 두 core를 띄우려 든다(spec/03 2.2절 3단계).
  // 기존 시험이 못 잡는 이유: closing(replace) 답은 hello·host.workspaces.set에서만 시험했다. 버전이 다른 연결은 core.closing 방송을 못 받는다.
  // 기대값 출처: spec/03 2.2절(요청이 reason: 'replace'인 closing 오류를 받은 화면은 설치도 core 띄우기도 하지 않는다).
  // 경우: 옛 core가 core.replace에 closing(replace)로 답하고 내려간다 → 다른 화면이 새 core를 띄운다.
  for (const idle of [false, true]) {
    it(`core.replace 답이 closing(${idle ? 'idle' : 'replace'})이면 ${idle ? '교체 대기 없이 바로 띄워' : '설치·띄우기 없이 새 core를 기다려'} 붙는다`, async () => {
      machine = new Machine(sock, OLD);
      const old = await oldCore(0);
      old.handlers['core.replace'] = (_p, write, id) => {
        write([{ jsonrpc: '2.0', id, error: { code: -32000, message: 'closing', data: { kind: 'closing', reason: idle ? 'idle' : 'replace' } } }]);
        setTimeout(() => old.shutdown(), 30);
        return NO_REPLY;
      };
      const { c, calls } = client(NEW, { timing: { ...TIMING, connectLimitMs: 10_000 } });
      c.start(NEW);
      await waitFor(() => old.stopped, '옛 core 내려감');
      if (idle) {
        await waitFor(() => calls.spawn >= 1, '일반 종료는 이 화면이 새 core를 띄운다', 5000);
        return;
      }
      await new Promise((r) => setTimeout(r, 150));
      assert.strictEqual(calls.install, 0);
      assert.strictEqual(calls.spawn, 0);
      machine.installedVersion = NEW;
      await machine.startCore(NEW); // 먼저 바꾼 화면이 띄운 새 core
      await waitFor(() => c.state === 'ready', '새 core에 붙음');
      assert.strictEqual(calls.install, 0);
      assert.strictEqual(calls.spawn, 0);
    });
  }

  // 잡는 결함(E-5): core가 일반 종료(idle)로 내려가는 중에 붙은 화면도 교체로 보고 새 core를 기다려, 10초 동안 아무것도 띄우지 않는다.
  // 시계를 바꾸지 않고 기다림의 한도(connectLimitMs)를 크게 잡아, 한도보다 훨씬 이르게 띄우는지(일반 종료)와
  // 한도가 지나서야 띄우는지(교체)를 일어난 일로 잰다.
  for (const where of ['hello', 'host.workspaces.set'] as const) {
    it(`${where} 답이 closing(idle)이면 교체를 기다리지 않고 바로 새 core를 띄워 붙는다`, async () => {
      machine = new Machine(sock, NEW);
      const old = await machine.startCore(NEW);
      old.handlers[where] = (_p, write, id) => {
        write([{ jsonrpc: '2.0', id, error: { code: -32000, message: 'closing', data: { kind: 'closing', reason: 'idle' } } }]);
        setTimeout(() => old.shutdown(), 30);
        return NO_REPLY;
      };
      const { c, calls } = client(NEW, { timing: { ...TIMING, connectLimitMs: 10_000 } });
      const t0 = Date.now();
      c.start(NEW);
      await waitFor(() => c.state === 'ready' && machine.core !== old, '새 core에 붙음', 5000);
      assert.ok(Date.now() - t0 < 5000, '교체 대기 한도(10초)를 기다리지 않는다');
      assert.strictEqual(calls.spawn, 1, '일반 종료는 이 화면이 새 core를 띄운다');
    });
  }

  it('hello 답이 closing(replace)인데 새 core가 안 뜨면 대기 한도가 지나서야 일반 복구로 띄운다', async () => {
    machine = new Machine(sock, NEW);
    const old = await machine.startCore(NEW);
    old.handlers['hello'] = (_p, write, id) => {
      write([{ jsonrpc: '2.0', id, error: { code: -32000, message: 'closing', data: { kind: 'closing', reason: 'replace' } } }]);
      setTimeout(() => old.shutdown(), 30);
      return NO_REPLY;
    };
    const { c, calls } = client(NEW, { timing: { ...TIMING, connectLimitMs: 700 } });
    c.start(NEW);
    await waitFor(() => old.stopped, '옛 core 내려감');
    const stoppedAt = Date.now();
    await waitFor(() => calls.spawn >= 1, '대기 한도 뒤 띄움', 5000);
    assert.ok(Date.now() - stoppedAt >= 600, `한도(700ms)가 지나기 전에 띄우지 않는다(${Date.now() - stoppedAt}ms)`);
  });

  it('준비 전(host.workspaces.set 답 전)에 알림을 받고 끊긴 연결도 onDisconnected로 끝을 한 번 알린다 — 그 알림의 단추가 다음 core로 가지 않게', async () => {
    machine = new Machine(sock, NEW);
    const old = await machine.startCore(NEW);
    old.handlers['host.workspaces.set'] = () => {
      old.emit('notice', { noticeId: 'notice-1', kind: 'hook-failed', message: 'm' });
      setTimeout(() => old.shutdown(), 10);
      return NO_REPLY;
    };
    const { c } = client(NEW);
    const api = createCoreApi(c);
    const log: string[] = [];
    api.on('notice', () => log.push('notice'));
    api.onDisconnected(() => log.push('lost'));
    api.onConnected(() => log.push('connected'));
    c.start(NEW);
    await waitFor(() => log.includes('connected'), '새 core에 붙음');
    assert.deepStrictEqual(log, ['notice', 'lost', 'connected']);
  });

  // 잡는 결함(f4): 준비 전에 받은 알림의 단추를 소켓이 닫히기 전에 누르면, 그 요청이 대기열에 들어 있다가 다음 core가 ready일 때 나간다.
  it('준비 전(host.workspaces.set 답 전)에 받은 알림의 단추를 연결이 닫히기 전에 눌러도, 새 core에는 notice.action이 가지 않는다', async () => {
    machine = new Machine(sock, NEW);
    const old = await machine.startCore(NEW);
    old.handlers['host.workspaces.set'] = () => {
      old.emit('notice', { noticeId: 'notice-1', kind: 'hook-failed', message: 'm', actions: [{ id: 'reinstall', label: '다시 설치' }] });
      return NO_REPLY; // 준비 전에 머문다
    };
    const { c } = client(NEW);
    const api = createCoreApi(c);
    let pressed: Promise<unknown> | undefined;
    api.on('notice', (n) => {
      // 알림 처리기 안에서(동기) 알림을 낸 연결을 잡고, 아직 준비 전인 채로 단추를 누른다.
      const issuedOn = api.currentConnection();
      assert.notStrictEqual(issuedOn, null);
      pressed = api.notice.action({ noticeId: n.noticeId, actionId: 'reinstall' }, issuedOn!).then(
        () => 'sent',
        (e: CoreRequestError) => e.kind,
      );
    });
    c.start(NEW);
    await waitFor(() => pressed !== undefined, '알림이 와서 단추를 누름');
    assert.notStrictEqual(c.state, 'ready');
    old.shutdown(); // 준비 전에 연결이 닫힌다
    assert.strictEqual(await pressed, 'disconnected');
    await waitFor(() => c.state === 'ready' && machine.core !== old, '새 core에 붙음');
    await c.request('core.ping', {}); // 왕복: 앞서 보낸 줄이 있었다면 새 core가 이미 받았다
    assert.ok(!machine.core!.received.includes('notice.action'), `새 core가 받은 요청: ${machine.core!.received.join(', ')}`);
  });

  it('알림을 낸 연결이 ready로 붙으면 그 연결로 notice.action이 간다', async () => {
    machine = new Machine(sock, NEW);
    const core = await machine.startCore(NEW);
    let release: () => void = () => undefined;
    core.handlers['host.workspaces.set'] = (p, write, id) => {
      core.emit('notice', { noticeId: 'notice-1', kind: 'hook-failed', message: 'm' });
      release = () => write([{ jsonrpc: '2.0', id, result: { workspaces: p.workspaces.map((path: string) => ({ path, workspaceId: 'ws-1' })) } }]);
      return NO_REPLY;
    };
    const { c } = client(NEW);
    const api = createCoreApi(c);
    let pressed: Promise<unknown> | undefined;
    api.on('notice', (n) => {
      pressed = api.notice.action({ noticeId: n.noticeId, actionId: 'reinstall' }, api.currentConnection()!);
    });
    c.start(NEW);
    await waitFor(() => pressed !== undefined, '알림이 와서 단추를 누름');
    release();
    await pressed;
    assert.ok(core.received.includes('notice.action'));
  });

  it('16MiB를 넘는 요청은 보내지 않고 그 요청만 invalid로 실패하며 연결은 그대로다', async () => {
    machine = new Machine(sock, NEW);
    const core = await machine.startCore(NEW);
    const { c } = client(NEW);
    c.start(NEW);
    await waitFor(() => c.state === 'ready', 'ready');
    const big = 'A'.repeat(16 * 1024 * 1024);
    await assert.rejects(
      c.request('attachment.save', { workspaceId: 'ws-1', sessionId: 's1', name: 'big.bin', dataBase64: big }),
      (e: CoreRequestError) => e.kind === 'invalid',
    );
    await c.request('core.ping', {});
    assert.ok(!core.received.includes('attachment.save'));
    assert.strictEqual(c.state, 'ready');
  });

  it('session.open·create·context.refine은 긴 시한을 쓰고 나머지 요청은 기본 시한을 쓴다', async () => {
    machine = new Machine(sock, NEW);
    const core = await machine.startCore(NEW);
    const later = (result: unknown) => (_p: unknown, write: (m: object[]) => void, id: number) => {
      setTimeout(() => write([{ jsonrpc: '2.0', id, result }]), 150);
      return NO_REPLY;
    };
    core.handlers['session.open'] = later({ snapshot: { seq: 0, dataBase64: '' }, cols: 80, rows: 24, running: true });
    core.handlers['session.create'] = later({ sessionId: 's9', snapshot: { seq: 0, dataBase64: '' } });
    core.handlers['context.refine'] = later({});
    core.handlers['session.list'] = later([]);
    const { c } = client(NEW, { timing: { ...TIMING, requestTimeoutMs: 50, slowRequestTimeoutMs: 1000 } });
    c.start(NEW);
    await waitFor(() => c.state === 'ready', 'ready');
    await Promise.all([
      c.request('session.open', { sessionId: 's1', cols: 80, rows: 24 }),
      c.request('session.create', { workspacePath: '/w/project', kind: 'cli', harness: 'claude', cols: 80, rows: 24 }),
      c.request('context.refine', { workspaceId: 'ws-1' }),
    ]);
    await assert.rejects(c.request('session.list', { workspaceId: 'ws-1' }), (e: CoreRequestError) => e.kind === 'timeout');
  });
});
