// core 연결 클라이언트(spec/03 2.1~2.3·5절). 창 하나가 core 연결 하나다.
//   - 붙기: 소켓에 붙어 보고, 없으면 self-install → serve 띄우기 → 0.2초 간격 10초까지 다시 붙기.
//   - hello로 버전을 맞추고, 다르면 2.2절 교체 흐름(질문 → core.replace → 새 core)을 밟는다.
//   - 끊기면 답을 못 받은 요청을 실패시키고 같은 길로 다시 붙는다. 이벤트 구독은 연결이 아니라 이 객체에 걸리므로
//     다시 붙어도 이어진다. 다시 붙으면 host.workspaces.set을 다시 보낸다.
//   - 요청 시한은 30초(붙기를 기다린 시간 포함).
// vscode에 의존하지 않는다 — 질문 창·알림·실행 파일 부르기는 옵션으로 받는다.
import * as net from 'net';
import type {
  App,
  ErrorData,
  ErrorKind,
  Event,
  HelloResult,
  HostWorkspace,
  HostWorkspacesSetResult,
  MethodName,
  PROTOCOL,
  RequestParams,
  RequestResult,
} from '@agentbridge/ui/protocol';
import { compareVersions, type SelfInstallOutcome, type ServeHandle } from './coreInstall';

// protocol 값은 타입으로만 가져온다(packages/ui는 ESM 원본이라 시험 실행기가 값을 읽지 못한다). 생성된 PROTOCOL이 바뀌면
// 이 줄이 typecheck에서 깨진다.
const PROTOCOL_VERSION: typeof PROTOCOL = 1;

export type EventMethod = Event['method'];
export type EventParams<M extends EventMethod> = Extract<Event, { method: M }> extends { params: infer P } ? P : undefined;

/** core가 준 오류 종류 + 클라이언트가 내는 셋(시한·끊김·붙을 수 없음). */
export type ClientErrorKind = ErrorKind | 'timeout' | 'disconnected' | 'unavailable';

export class CoreRequestError extends Error {
  constructor(
    message: string,
    readonly kind: ClientErrorKind,
    readonly data?: ErrorData,
  ) {
    super(message);
    this.name = 'CoreRequestError';
  }
}

export interface Disposable {
  dispose(): void;
}

export interface Timing {
  /** 붙기 재시도 간격. */
  retryMs: number;
  /** serve를 띄운 뒤 붙기를 기다리는 한도. */
  connectLimitMs: number;
  /** 띄운 serve가 바로 끝났을 때 다시 띄우기까지. */
  respawnDelayMs: number;
  /** self-install이 core-running이면 붙기부터 다시 하기까지. */
  coreRunningRetryMs: number;
  requestTimeoutMs: number;
}

export const DEFAULT_TIMING: Timing = {
  retryMs: 200,
  connectLimitMs: 10_000,
  respawnDelayMs: 1_000,
  coreRunningRetryMs: 1_000,
  requestTimeoutMs: 30_000,
};

export interface CoreClientOptions {
  sockPath: string;
  app: App;
  /** 싣고 온 실행 파일을 정식 위치에 둔다(self-install). 개발 창은 설치하지 않고 'unchanged'를 돌려준다. */
  install(): Promise<SelfInstallOutcome>;
  /** core 서버를 띄운다. */
  spawnServe(): ServeHandle;
  /** 옛 core에 도는 세션이 있을 때 바꿀지 묻는다. 참이면 바꾼다. */
  confirmReplace(runningSessions: number): Promise<boolean>;
  /** 이 화면이 core보다 옛 버전이다(화면 업데이트 안내). core 버전을 모르면 null. */
  updateNeeded(coreVersion: string | null): void;
  /** 띄우기·붙기가 실패했다. 다음 요청이 다시 붙기를 시작한다. */
  failed(error: Error): void;
  log?(line: string): void;
  timing?: Partial<Timing>;
}

export type CoreClientState = 'idle' | 'connecting' | 'waiting' | 'ready' | 'update-needed' | 'failed' | 'disposed';

export interface ConnectedInfo {
  hostId: string;
  coreVersion: string;
  /** host.workspaces.set 답. 폴더가 없으면 빈 배열. */
  workspaces: HostWorkspace[];
  /** 끊겼다가 다시 붙었으면 참. */
  reconnect: boolean;
}

export interface RequestOptions<M extends MethodName> {
  /** 답을 받은 순간(그 뒤 줄의 이벤트보다 먼저) 부른다. 답이 오류면 부르지 않는다. */
  onReply?: (result: RequestResult<M>) => void;
}

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

// ─── 연결 하나: 줄 단위 JSON-RPC ───

interface Pending {
  resolve(v: unknown): void;
  reject(e: Error): void;
  onReply?(v: unknown): void;
}

class Connection {
  private buf: Buffer = Buffer.alloc(0);
  private nextId = 1;
  private readonly pending = new Map<number, Pending>();
  readonly closed: Promise<void>;

  private constructor(
    private readonly sock: net.Socket,
    private readonly onEvent: (method: string, params: unknown) => void,
  ) {
    sock.on('data', (d: Buffer) => this.feed(d));
    sock.on('error', () => { /* close가 뒤따른다 */ });
    this.closed = new Promise((resolve) => {
      sock.once('close', () => {
        const err = new CoreRequestError('core 연결이 끊겼다', 'disconnected');
        for (const p of this.pending.values()) p.reject(err);
        this.pending.clear();
        resolve();
      });
    });
  }

  /** 붙지 못하면 null. */
  static open(path: string, onEvent: (method: string, params: unknown) => void): Promise<Connection | null> {
    return new Promise((resolve) => {
      const sock = net.createConnection(path);
      const onError = () => {
        sock.destroy();
        resolve(null);
      };
      sock.once('error', onError);
      sock.once('connect', () => {
        sock.off('error', onError);
        resolve(new Connection(sock, onEvent));
      });
    });
  }

  request(method: string, params: unknown, onReply?: (v: unknown) => void): Promise<unknown> {
    if (this.sock.destroyed) return Promise.reject(new CoreRequestError('core 연결이 끊겼다', 'disconnected'));
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject, onReply });
      this.sock.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
    });
  }

  close(): void {
    this.sock.destroy();
  }

  private feed(d: Buffer): void {
    this.buf = this.buf.length ? Buffer.concat([this.buf, d]) : d;
    let i: number;
    while ((i = this.buf.indexOf(0x0a)) >= 0) {
      const line = this.buf.subarray(0, i).toString('utf8');
      this.buf = this.buf.subarray(i + 1);
      if (line) this.handle(line);
    }
  }

  // 한 줄씩 동기로 처리한다 — 답의 onReply가 그 뒤 줄의 이벤트보다 먼저 돈다.
  private handle(line: string): void {
    let msg: { id?: unknown; method?: unknown; params?: unknown; result?: unknown; error?: { message?: string; data?: ErrorData } };
    try {
      msg = JSON.parse(line);
    } catch {
      return;
    }
    if (typeof msg.id === 'number') {
      const p = this.pending.get(msg.id);
      if (!p) return;
      this.pending.delete(msg.id);
      if (msg.error) {
        p.reject(new CoreRequestError(msg.error.message ?? 'core 오류', msg.error.data?.kind ?? 'failed', msg.error.data));
      } else {
        p.onReply?.(msg.result);
        p.resolve(msg.result);
      }
      return;
    }
    if (typeof msg.method === 'string') this.onEvent(msg.method, msg.params);
  }
}

// ─── 클라이언트: 붙기·교체·다시 붙기 ───

type Step = Connection | 'retry' | 'stop';

interface Waiter {
  send(): void;
  fail(e: Error): void;
}

export class CoreClient {
  private readonly timing: Timing;
  private stateValue: CoreClientState = 'idle';
  private version: string | null = null;
  private conn: Connection | null = null;
  private loop: Promise<void> | null = null;
  private everConnected = false;
  private workspacePaths: string[] = [];
  private workspaceResults: HostWorkspace[] = [];
  private waiters: Waiter[] = [];
  private readonly listeners = new Map<string, Set<(params: unknown) => void>>();
  private readonly connectedListeners = new Set<(info: ConnectedInfo) => void>();

  constructor(private readonly opts: CoreClientOptions) {
    this.timing = { ...DEFAULT_TIMING, ...opts.timing };
  }

  get state(): CoreClientState {
    return this.stateValue;
  }

  /** 붙기를 시작한다. `version`은 싣고 온 실행 파일의 버전이다(hello에 싣는다). */
  start(version: string): void {
    this.version = version;
    this.kick();
  }

  /** 이 화면이 연 워크스페이스 폴더. 붙을 때마다 host.workspaces.set으로 알린다. */
  setWorkspaces(paths: string[]): void {
    this.workspacePaths = paths;
  }

  /** 마지막 host.workspaces.set 답. */
  workspaces(): HostWorkspace[] {
    return this.workspaceResults;
  }

  request<M extends MethodName>(method: M, params: RequestParams<M>, opts?: RequestOptions<M>): Promise<RequestResult<M>> {
    if (this.stateValue === 'disposed') return Promise.reject(new CoreRequestError('core 연결이 끊겼다', 'disconnected'));
    if (this.stateValue === 'update-needed') {
      return Promise.reject(new CoreRequestError('화면을 업데이트해야 core에 붙는다', 'unavailable'));
    }
    const limit = this.timing.requestTimeoutMs;
    return new Promise((resolve, reject) => {
      let done = false;
      const finish = (f: () => void) => {
        if (done) return;
        done = true;
        clearTimeout(timer);
        f();
      };
      const timer = setTimeout(
        () => finish(() => reject(new CoreRequestError(`${method}: core가 ${limit / 1000}초 안에 답하지 않았다`, 'timeout'))),
        limit,
      );
      const send = () => {
        if (done) return;
        if (!this.conn) {
          finish(() => reject(new CoreRequestError('core 연결이 끊겼다', 'disconnected')));
          return;
        }
        this.conn
          .request(method, params, opts?.onReply as ((v: unknown) => void) | undefined)
          .then(
            (r) => finish(() => resolve(r as RequestResult<M>)),
            (e: Error) => finish(() => reject(e)),
          );
      };
      if (this.stateValue === 'ready') {
        send();
      } else {
        this.waiters.push({ send, fail: (e) => finish(() => reject(e)) });
        if (this.stateValue === 'failed') this.kick();
      }
    });
  }

  /** core 이벤트 구독. 다시 붙어도 이어진다. 처리기는 줄을 받은 순서대로 동기로 불린다. */
  on<M extends EventMethod>(method: M, handler: (params: EventParams<M>) => void): Disposable {
    let set = this.listeners.get(method);
    if (!set) {
      set = new Set();
      this.listeners.set(method, set);
    }
    const h = handler as (params: unknown) => void;
    set.add(h);
    return { dispose: () => set!.delete(h) };
  }

  /** 붙을 때마다(hello와 host.workspaces.set 뒤). */
  onConnected(handler: (info: ConnectedInfo) => void): Disposable {
    this.connectedListeners.add(handler);
    return { dispose: () => this.connectedListeners.delete(handler) };
  }

  dispose(): void {
    this.stateValue = 'disposed';
    this.conn?.close();
    this.conn = null;
    const err = new CoreRequestError('core 연결이 끊겼다', 'disconnected');
    for (const w of this.waiters.splice(0)) w.fail(err);
  }

  // ─── 안쪽 ───

  private get disposed(): boolean {
    return this.stateValue === 'disposed';
  }

  private log(line: string): void {
    this.opts.log?.(line);
  }

  private setState(s: CoreClientState): void {
    if (!this.disposed) this.stateValue = s;
  }

  private kick(): void {
    if (this.loop || this.disposed || this.version === null) return;
    this.loop = this.run()
      .catch((e: unknown) => this.fail(e instanceof Error ? e : new Error(String(e))))
      .finally(() => {
        this.loop = null;
        // 실패를 알리는 사이 들어온 요청이 있으면 다시 붙어 본다.
        if (this.stateValue === 'failed' && this.waiters.length > 0) this.kick();
      });
  }

  private fail(e: Error): void {
    if (this.disposed) return;
    this.log(`core 연결 실패: ${e.message}`);
    this.setState('failed');
    for (const w of this.waiters.splice(0)) w.fail(new CoreRequestError(e.message, 'unavailable'));
    this.opts.failed(e);
  }

  private needUpdate(coreVersion: string | null): void {
    this.log(`화면이 core보다 옛 버전이다 (core ${coreVersion ?? '알 수 없음'})`);
    this.setState('update-needed');
    for (const w of this.waiters.splice(0)) w.fail(new CoreRequestError('화면을 업데이트해야 core에 붙는다', 'unavailable'));
    this.opts.updateNeeded(coreVersion);
  }

  private dispatch = (method: string, params: unknown): void => {
    const set = this.listeners.get(method);
    if (!set) return;
    for (const h of [...set]) {
      try {
        h(params);
      } catch (e) {
        this.log(`${method} 처리기 오류: ${String(e)}`);
      }
    }
  };

  private async open(): Promise<Connection | null> {
    const c = await Connection.open(this.opts.sockPath, this.dispatch);
    if (c && this.disposed) {
      c.close();
      return null;
    }
    return c;
  }

  private async run(): Promise<void> {
    while (!this.disposed) {
      this.setState('connecting');
      let step: Step | null = await this.open();
      if (this.disposed) return;
      if (!step) step = await this.bringUp();
      if (step === 'stop') return;
      if (step === 'retry') continue;
      const result = await this.handshake(step);
      if (result === 'stop') return;
      if (result === 'ready') {
        await step.closed;
        this.conn = null;
        if (this.disposed) return;
        this.log('core 연결이 끊겼다. 다시 붙는다');
      } else {
        await sleep(this.timing.retryMs);
      }
    }
  }

  // core가 없을 때: self-install → serve 띄우기 → 붙을 때까지(spec/03 2.1·12.1절).
  private async bringUp(): Promise<Step> {
    let outcome: SelfInstallOutcome;
    try {
      outcome = await this.opts.install();
    } catch (e) {
      this.fail(e instanceof Error ? e : new Error(String(e)));
      return 'stop';
    }
    if (this.disposed) return 'stop';
    if (outcome === 'newer-installed') {
      this.needUpdate(null);
      return 'stop';
    }
    if (outcome === 'core-running') {
      await sleep(this.timing.coreRunningRetryMs);
      return 'retry';
    }
    const deadline = Date.now() + this.timing.connectLimitMs;
    let serve = this.opts.spawnServe();
    let exitedAt: number | null = null;
    const watch = (h: ServeHandle) => void h.exited.then(() => {
      if (serve === h) exitedAt = Date.now();
    });
    watch(serve);
    while (!this.disposed && Date.now() < deadline) {
      const c = await this.open();
      if (c) return c;
      if (exitedAt !== null && Date.now() - exitedAt >= this.timing.respawnDelayMs) {
        serve = this.opts.spawnServe();
        exitedAt = null;
        watch(serve);
      }
      await sleep(this.timing.retryMs);
    }
    if (this.disposed) return 'stop';
    this.fail(new Error(`core를 ${this.timing.connectLimitMs / 1000}초 안에 띄우지 못했다`));
    return 'stop';
  }

  private async handshake(conn: Connection): Promise<'ready' | 'retry' | 'stop'> {
    let hello: HelloResult;
    try {
      hello = (await conn.request('hello', {
        client: 'host',
        app: this.opts.app,
        version: this.version!,
        protocol: PROTOCOL_VERSION,
      })) as HelloResult;
    } catch (e) {
      if (e instanceof CoreRequestError && e.kind === 'version-mismatch') return this.replace(conn, e.data);
      conn.close();
      if (e instanceof CoreRequestError && (e.kind === 'closing' || e.kind === 'disconnected')) return 'retry';
      this.fail(e instanceof Error ? e : new Error(String(e)));
      return 'stop';
    }

    let workspaces: HostWorkspace[] = [];
    if (this.workspacePaths.length > 0) {
      try {
        const r = (await conn.request('host.workspaces.set', { workspaces: this.workspacePaths })) as HostWorkspacesSetResult;
        workspaces = r.workspaces;
      } catch (e) {
        if (e instanceof CoreRequestError && e.kind === 'disconnected') return 'retry';
        this.log(`host.workspaces.set 실패: ${String(e)}`);
      }
    }
    if (this.disposed) {
      conn.close();
      return 'stop';
    }
    this.workspaceResults = workspaces;
    this.conn = conn;
    this.setState('ready');
    const info: ConnectedInfo = {
      hostId: hello.hostId ?? '',
      coreVersion: hello.coreVersion,
      workspaces,
      reconnect: this.everConnected,
    };
    this.everConnected = true;
    this.log(`core ${hello.coreVersion}에 붙었다${info.reconnect ? ' (다시 붙음)' : ''}`);
    for (const w of this.waiters.splice(0)) w.send();
    for (const h of [...this.connectedListeners]) {
      try {
        h(info);
      } catch (e) {
        this.log(`붙음 처리기 오류: ${String(e)}`);
      }
    }
    return 'ready';
  }

  // 버전이 다른 core(spec/03 2.2절). 이 연결에서는 core.replace만 받는다.
  private async replace(conn: Connection, data: ErrorData | undefined): Promise<'retry' | 'stop'> {
    const coreVersion = data?.coreVersion ?? null;
    if (coreVersion !== null && compareVersions(this.version!, coreVersion) < 0) {
      conn.close();
      this.needUpdate(coreVersion);
      return 'stop';
    }
    let running = data?.runningSessions ?? 0;
    for (;;) {
      if (running > 0) {
        this.setState('waiting');
        const yes = await this.opts.confirmReplace(running);
        if (this.disposed) {
          conn.close();
          return 'stop';
        }
        if (!yes) {
          // 미루면 붙지 않고 기다린다. 옛 core가 내려가면 이 연결이 닫히고 처음부터 다시 한다.
          this.log(`옛 core ${coreVersion ?? ''} 교체를 미뤘다. 옛 core가 내려가길 기다린다`);
          await conn.closed;
          return 'retry';
        }
      }
      try {
        await conn.request('core.replace', { expectedSessions: running });
        this.log(`옛 core ${coreVersion ?? ''}를 내렸다`);
        await conn.closed;
        return 'retry';
      } catch (e) {
        if (e instanceof CoreRequestError && e.kind === 'sessions-changed') {
          running = e.data?.runningSessions ?? running;
          continue;
        }
        // 다른 화면이 먼저 바꿔 내려가는 중(closing)이거나 끊겼다.
        conn.close();
        await conn.closed;
        return 'retry';
      }
    }
  }
}
