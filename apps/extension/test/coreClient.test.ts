// core 연결 클라이언트 — 가짜 core(유닉스 소켓 서버)로 붙기·버전 교체·다시 붙기·시한을 본다(spec/03 2.1~2.3·7.3절).
import * as assert from 'assert';
import * as net from 'net';
import { mkdtempSync, rmSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import { CoreClient, CoreRequestError, type CoreClientOptions } from '../src/core/coreClient';
import { createCoreApi } from '../src/core/coreApi';
import type { SelfInstallOutcome, ServeHandle } from '../src/core/coreInstall';

const OLD = '0.12.2';
const NEW = '0.13.0';
const NO_REPLY = Symbol('no-reply');

type Handler = (params: any, write: (msgs: object[]) => void, id: number) => unknown;

/** 가짜 core. hello 버전 판정, host.workspaces.set, core.replace(도는 세션 수 비교 뒤 내려가기)를 흉내 낸다. */
class FakeCore {
  readonly received: string[] = [];
  readonly handlers: Record<string, Handler> = {};
  running = 0;
  closing = false;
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
    rmSync(this.sock, { force: true });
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
    if (this.closing) return err({ kind: 'closing' });
    if (msg.method === 'hello') {
      if (msg.params.version !== this.version) {
        return err({ kind: 'version-mismatch', coreVersion: this.version, runningSessions: this.running });
      }
      this.hosts.add(c);
      return ok({ coreVersion: this.version, protocol: 1, hostId: `h${this.hosts.size}`, runningSessions: this.running });
    }
    if (msg.method === 'core.replace') {
      if (msg.params.expectedSessions !== this.running) return err({ kind: 'sessions-changed', runningSessions: this.running });
      ok({});
      this.closing = true;
      setTimeout(() => this.shutdown(), 30); // 도는 PTY를 끝내는 시간
      return;
    }
    if (msg.method === 'host.workspaces.set') {
      return ok({ workspaces: msg.params.workspaces.map((path: string) => ({ path, workspaceId: 'ws-1' })) });
    }
    const h = this.handlers[msg.method];
    const r = h ? h(msg.params, write, msg.id) : {};
    if (r !== NO_REPLY) ok(r);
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

const TIMING = { retryMs: 10, connectLimitMs: 3000, respawnDelayMs: 50, coreRunningRetryMs: 50, requestTimeoutMs: 3000 };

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
    sock = join(dir, 'core.sock');
  });

  afterEach(() => {
    for (const c of clients.splice(0)) c.dispose();
    for (const c of cores.splice(0)) c.shutdown();
    machine?.core?.shutdown();
    rmSync(dir, { recursive: true, force: true });
  });

  function client(version: string, extra: Partial<CoreClientOptions> = {}) {
    const calls = { confirm: [] as number[], updateNeeded: [] as (string | null)[], failed: [] as Error[] };
    const c = new CoreClient({
      sockPath: sock,
      app: 'vscode',
      ...machine.options(version),
      confirmReplace: async (n) => {
        calls.confirm.push(n);
        return true;
      },
      updateNeeded: (v) => calls.updateNeeded.push(v),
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
    it(`화면이 core보다 옛 버전이면 core를 내리지 않고 업데이트를 안내한다 (${title})`, async () => {
      machine = new Machine(sock, theirs);
      const core = await machine.startCore(theirs);
      const { c, calls } = client(mine);
      c.start(mine);
      await waitFor(() => calls.updateNeeded.length === 1, '업데이트 안내');
      assert.deepStrictEqual(calls.updateNeeded, [theirs]);
      assert.ok(!core.received.includes('core.replace'));
      await assert.rejects(c.request('core.ping', {}), (e: CoreRequestError) => e.kind === 'unavailable');
    });
  }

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
});
