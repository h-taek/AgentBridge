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
  Platform,
  HostWorkspace,
  HostWorkspacesSetResult,
  MethodName,
  PROTOCOL,
  RequestParams,
  RequestResult,
  Text,
} from '@ergane/ui/protocol';
import { compareVersions, type SelfInstallOutcome, type ServeHandle } from './coreInstall';

// protocol 값은 타입으로만 가져온다(packages/ui는 ESM 원본이라 시험 실행기가 값을 읽지 못한다). 생성된 PROTOCOL이 바뀌면
// 이 줄이 typecheck에서 깨진다.
const PROTOCOL_VERSION: typeof PROTOCOL = 1;

export type EventMethod = Event['method'];
export type EventParams<M extends EventMethod> = Extract<Event, { method: M }> extends { params: infer P } ? P : undefined;

/** core가 준 오류 종류 + 클라이언트가 내는 셋(시한·끊김·붙을 수 없음). */
export type ClientErrorKind = ErrorKind | 'timeout' | 'disconnected' | 'unavailable';

/** 오류를 표시 언어의 문장으로 만드는 함수. 활성화할 때 넣는다(이 파일은 vscode에 의존하지 않는다). 넣기 전에는 원문을 쓴다. */
let describe = (_kind: ClientErrorKind, raw: string, _text?: Text): string => raw;
export function setErrorSentence(fn: typeof describe): void {
  describe = fn;
}

export class CoreRequestError extends Error {
  constructor(
    message: string,
    readonly kind: ClientErrorKind,
    readonly data?: ErrorData,
    text: Text | undefined = data?.text,
  ) {
    super(describe(kind, message, text));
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
  /** self-install이 core-running이나 old-windows면 붙기부터 다시 하기까지. */
  coreRunningRetryMs: number;
  requestTimeoutMs: number;
  /** 하니스를 띄우거나 실행하는 요청(SLOW_METHODS)의 시한. */
  slowRequestTimeoutMs: number;
  /**
   * 버전이 다른 core가 스스로 내려가기를 기다리는 한도. 지나면 업데이트를 안내하거나 교체를 묻는다.
   * core의 유예(5초, spec/03 2.1절)보다 길어야 한다.
   */
  handoverLimitMs: number;
}

const DEFAULT_TIMING: Timing = {
  retryMs: 200,
  connectLimitMs: 10_000,
  respawnDelayMs: 1_000,
  coreRunningRetryMs: 1_000,
  requestTimeoutMs: 30_000,
  slowRequestTimeoutMs: 120_000,
  handoverLimitMs: 7_000,
};

export interface CoreClientOptions {
  sockPath: string | (() => string | null);
  app: App;
  /** 익스텐션 버전(hello `appVersion`, spec/03 5.2절). 업데이트 안내 문서를 고르는 데 쓴다. */
  appVersion: string;
  /** 싣고 온 실행 파일을 정식 위치에 둔다(self-install). 개발 창은 설치하지 않고 'unchanged'를 돌려준다. */
  install(): Promise<SelfInstallOutcome>;
  /** core 서버를 띄운다. */
  spawnServe(): ServeHandle;
  /** 옛 core에 도는 세션이 있을 때 바꿀지 묻는다. 참이면 바꾼다. */
  confirmReplace(runningSessions: number): Promise<boolean>;
  /** 이 화면이 core보다 옛 버전이다(화면 업데이트 안내). core 버전을 모르면 null. */
  updateNeeded(coreVersion: string | null): void;
  /**
   * 옛 이름(AgentBridge)의 창이 남아 데이터를 옮기지 못했다. 한 번만 부르고, 창이 없어질 때까지 계속 다시 해 본다(spec/03 12.3절).
   * `gone`은 옛 창이 없어져 기다림이 끝나면 풀린다.
   */
  oldWindows(gone: Promise<void>): void;
  /** 띄우기·붙기가 실패했다. 다음 요청이 다시 붙기를 시작한다. */
  failed(error: Error): void;
  log?(line: string): void;
  timing?: Partial<Timing>;
}

export type CoreClientState = 'idle' | 'connecting' | 'waiting' | 'ready' | 'update-needed' | 'failed' | 'disposed';

export interface ConnectedInfo {
  hostId: string;
  coreVersion: string;
  platform?: Platform;
  /** host.workspaces.set 답. 폴더가 없으면 빈 배열. */
  workspaces: HostWorkspace[];
  /** 끊겼다가 다시 붙었으면 참. */
  reconnect: boolean;
}

export interface RequestOptions<M extends MethodName> {
  /** 답을 받은 순간(그 뒤 줄의 이벤트보다 먼저) 부른다. 답이 오류면 부르지 않는다. */
  onReply?: (result: RequestResult<M>) => void;
  /** 시한·처리기 오류로 실패한 순간(그 뒤 줄의 이벤트보다 먼저) 부른다. core가 준 오류 답과 끊김에는 부르지 않는다. */
  onFail?: (error: CoreRequestError) => void;
  /**
   * 이 연결로만 보낸다(`currentConnection()`이 준 값). 그 연결이 이미 끝났거나, 준비를 기다리는 사이 끝나면 다음 연결로 넘기지 않고
   * 끊김으로 실패한다. 이벤트가 낸 단추처럼 그 연결의 core에만 뜻이 있는 요청에 쓴다.
   */
  connection?: ConnectionId;
}

/** 연결 하나를 가리키는 번호. 연결마다 새로 매긴다. */
export type ConnectionId = number;

/** 받는 한 줄의 상한(개행 뺀 바이트, spec/03 5.1절). 넘으면 그 연결을 닫는다. */
const MAX_LINE_BYTES = 16 * 1024 * 1024;

/** 하니스를 띄우거나(경로 조회·콜드 스타트) 실행하는(정제 60초 + 기록) 요청. 긴 시한을 쓴다. */
const SLOW_METHODS: ReadonlySet<MethodName> = new Set<MethodName>(['session.create', 'session.open', 'context.refine']);

const disconnected = () => new CoreRequestError('core 연결이 끊겼다', 'disconnected');


// ─── 연결 하나: 줄 단위 JSON-RPC ───

interface Pending {
  resolve(v: unknown): void;
  reject(e: Error): void;
  onReply?(v: unknown): void;
  onFail?(e: CoreRequestError): void;
  timer?: NodeJS.Timeout;
  deadline?: number;
  method: string;
}

const timedOut = (method: string) => new CoreRequestError(`${method}: core가 시한 안에 답하지 않았다`, 'timeout', undefined, { code: 'core.unresponsive', args: {} });

/** onFail을 먼저(동기로) 부르고 실패로 돌려준다. onFail이 던져도 실패는 그대로 간다. */
function failWith(p: { onFail?(e: CoreRequestError): void; reject(e: Error): void }, e: CoreRequestError): void {
  try {
    p.onFail?.(e);
  } catch {
    /* 실패 처리기 오류는 버린다 */
  }
  p.reject(e);
}

class Connection {
  /** 아직 개행이 오지 않은 조각들. 조각마다 통째로 복사하지 않고 줄이 끝날 때 한 번 붙인다. */
  private parts: Buffer[] = [];
  private partsLen = 0;
  private isClosed = false;
  /**
   * 이 연결로 교체(`core.replace`)로 내려간다는 것을 알았다 — 다른 화면이 core를 바꾸고 새 core를 띄운다(spec/03 2.2절).
   * 알리는 길은 둘이고 여기서만 판정한다: `core.closing {reason: 'replace'}` 이벤트(붙은 화면만 받는다), 그리고 어느 요청이든
   * `error.data.reason: 'replace'`인 `closing` 오류 답(버전이 다른 연결의 `core.replace`·`hello`·`host.workspaces.set` 등).
   */
  replaced = false;
  /** `CoreClient`가 연결을 쥘 때 매기는 번호. */
  serial: ConnectionId = 0;
  private nextId = 1;
  private readonly pending = new Map<number, Pending>();
  readonly closed: Promise<void>;
  private readonly sock: net.Socket;
  private readonly onEvent: (method: string, params: unknown) => void;

  private constructor(sock: net.Socket, onEvent: (method: string, params: unknown) => void) {
    this.sock = sock;
    this.onEvent = onEvent;
    sock.on('data', (d: Buffer) => this.feed(d));
    sock.on('error', () => { /* close가 뒤따른다 */ });
    this.closed = new Promise((resolve) => {
      sock.once('close', () => {
        this.isClosed = true;
        for (const p of this.pending.values()) {
          clearTimeout(p.timer);
          p.reject(disconnected());
        }
        this.pending.clear();
        resolve();
      });
    });
  }

  /** 붙지 못하면 null. `own`은 붙는 중인 소켓을 맡고(dispose가 닫을 수 있게) `release`는 그 소켓을 놓는다. */
  static open(
    path: string,
    onEvent: (method: string, params: unknown) => void,
    own: (sock: net.Socket) => void,
    release: (sock: net.Socket) => void,
  ): Promise<Connection | null> {
    return new Promise((resolve) => {
      const sock = net.createConnection(path);
      own(sock);
      let settled = false;
      const fail = () => {
        if (settled) return;
        settled = true;
        release(sock);
        sock.destroy();
        resolve(null);
      };
      sock.once('error', fail);
      sock.once('close', fail);
      sock.once('connect', () => {
        if (settled) return;
        settled = true;
        sock.off('error', fail);
        sock.off('close', fail);
        release(sock);
        resolve(new Connection(sock, onEvent));
      });
    });
  }

  /** `deadline`(시각, ms)까지 답이 없으면 시한 실패로 돌려주고 기다림 목록에서 지운다. 늦은 답은 버린다. */
  request(
    method: string,
    params: unknown,
    opts: { onReply?: (v: unknown) => void; onFail?: (e: CoreRequestError) => void; deadline?: number } = {},
  ): Promise<unknown> {
    if (this.isClosed || this.sock.destroyed) return Promise.reject(disconnected());
    const id = this.nextId++;
    const line = JSON.stringify({ jsonrpc: '2.0', id, method, params });
    // core는 상한을 넘는 줄을 받으면 연결을 닫는다(spec/03 5.1절). 이 창의 모든 세션이 떨어지지 않게 그 요청만 실패시킨다.
    if (Buffer.byteLength(line, 'utf8') > MAX_LINE_BYTES) {
      return Promise.reject(new CoreRequestError(`${method}: 요청이 너무 크다(한 줄 16MiB 상한)`, 'invalid', undefined, { code: 'core.too-large', args: {} }));
    }
    return new Promise((resolve, reject) => {
      const p: Pending = { resolve, reject, onReply: opts.onReply, onFail: opts.onFail, deadline: opts.deadline, method };
      if (opts.deadline !== undefined) {
        if (Date.now() >= opts.deadline) {
          failWith(p, timedOut(method)); // 대기열에서 꺼낼 때 이미 시한이 지났으면 보내지 않는다
          return;
        }
        p.timer = setTimeout(() => {
          this.pending.delete(id);
          failWith(p, timedOut(method));
        }, opts.deadline - Date.now());
      }
      this.pending.set(id, p);
      this.sock.write(line + '\n');
    });
  }

  close(): void {
    this.isClosed = true;
    this.sock.destroy();
  }

  private feed(d: Buffer): void {
    let start = 0;
    while (!this.isClosed) {
      const i = d.indexOf(0x0a, start);
      if (i < 0) break;
      if (this.partsLen + (i - start) > MAX_LINE_BYTES) {
        this.close();
        return;
      }
      const line = this.partsLen > 0 ? Buffer.concat([...this.parts, d.subarray(start, i)]) : d.subarray(start, i);
      this.parts = [];
      this.partsLen = 0;
      start = i + 1;
      if (line.length > 0) this.handle(line.toString('utf8'));
    }
    if (this.isClosed || start >= d.length) return;
    this.parts.push(d.subarray(start));
    this.partsLen += d.length - start;
    if (this.partsLen > MAX_LINE_BYTES) this.close();
  }

  // 한 줄씩 동기로 처리한다 — 답의 onReply가 그 뒤 줄의 이벤트보다 먼저 돈다. 처리기가 던져도 뒤 줄은 이어 처리한다.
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
      clearTimeout(p.timer);
      // 이벤트 고리가 밀려 시한 타이머보다 답이 먼저 처리되는 경우: 시한이 지났으면 답을 버린다(onReply도 부르지 않는다).
      if (p.deadline !== undefined && Date.now() >= p.deadline) {
        failWith(p, timedOut(p.method));
        return;
      }
      if (msg.error) {
        if (msg.error.data?.kind === 'closing' && msg.error.data.reason === 'replace') this.replaced = true;
        p.reject(new CoreRequestError(msg.error.message ?? 'core 오류', msg.error.data?.kind ?? 'failed', msg.error.data));
        return;
      }
      try {
        p.onReply?.(msg.result);
      } catch (e) {
        failWith(p, new CoreRequestError(`답 처리기 오류: ${e instanceof Error ? e.message : String(e)}`, 'failed'));
        return;
      }
      p.resolve(msg.result);
      return;
    }
    if (typeof msg.method !== 'string') return;
    if (msg.method === 'core.closing' && (msg.params as { reason?: string } | undefined)?.reason === 'replace') {
      this.replaced = true;
    }
    this.onEvent(msg.method, msg.params);
  }
}

// ─── 클라이언트: 붙기·교체·다시 붙기 ───

type Step = Connection | 'retry' | 'stop';

interface Waiter {
  /** 이 연결로만 보낼 요청이면 그 연결. */
  connection?: ConnectionId;
  send(): void;
  fail(e: Error): void;
}

export class CoreClient {
  private readonly timing: Timing;
  private stateValue: CoreClientState = 'idle';
  private version: string | null = null;
  /** 지금 열린 연결(hello 전·교체 중 포함). 요청은 ready일 때만 보낸다. */
  private conn: Connection | null = null;
  /** 붙는 중인 소켓. */
  private connecting: net.Socket | null = null;
  private loop: Promise<void> | null = null;
  private everConnected = false;
  /** 다른 화면이 교체 중이라 띄우지 않고 다시 붙어 보기만 하는 한도(시각, ms). */
  private passiveUntil: number | null = null;
  /** 버전이 다른 core를 처음 만난 때부터 `handoverLimitMs` 뒤(시각, ms). 그 core가 없어지거나 붙으면 지운다. */
  private handoverUntil: number | null = null;
  /** 이 화면이 띄운 serve(기동 한도를 넘겨도 살아 있으면 다시 띄우지 않는다). */
  private serve: ServeHandle | null = null;
  private serveExitedAt: number | null = null;
  private workspacePaths: string[] | 'scratchpad' = [];
  private workspaceResults: HostWorkspace[] = [];
  private scratchpad: string | undefined;
  private waiters: Waiter[] = [];
  private readonly sleeps = new Set<{ timer: NodeJS.Timeout; wake(): void }>();
  private readonly listeners = new Map<string, Set<(params: unknown) => void>>();
  private readonly connectedListeners = new Set<(info: ConnectedInfo) => void>();
  private readonly disconnectedListeners = new Set<() => void>();
  // onConnected로 알린 연결(준비 전에 이벤트를 화면에 넘긴 연결 포함). 그 연결의 끝(core.closing 또는 소켓 닫힘)을 한 번만 알린다.
  private announced: Connection | null = null;
  private connectionCount = 0;
  private readonly opts: CoreClientOptions;

  constructor(opts: CoreClientOptions) {
    this.opts = opts;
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

  /**
   * 이 화면이 연 워크스페이스 폴더. 붙을 때마다 host.workspaces.set으로 알린다. 'scratchpad'면 폴더 없는 창이라
   * core가 hello로 알려 준 '폴더 없음' 워크스페이스 폴더를 알린다(spec/02 2.9절).
   */
  setWorkspaces(paths: string[] | 'scratchpad'): void {
    this.workspacePaths = paths;
  }

  /** core가 마지막 hello로 알려 준 '폴더 없음' 워크스페이스 폴더. 아직 붙지 않았으면 undefined. */
  scratchpadPath(): string | undefined {
    return this.scratchpad;
  }

  /** 마지막 host.workspaces.set 답. */
  workspaces(): HostWorkspace[] {
    return this.workspaceResults;
  }

  /** 요청 하나. 붙기를 기다린 시간을 포함해 시한(30초)을 넘기면 실패하고, 그 뒤 온 답은 버린다(onReply도 부르지 않는다). */
  request<M extends MethodName>(method: M, params: RequestParams<M>, opts?: RequestOptions<M>): Promise<RequestResult<M>> {
    if (this.stateValue === 'disposed') return Promise.reject(disconnected());
    if (this.stateValue === 'update-needed') {
      return Promise.reject(new CoreRequestError('화면을 업데이트해야 core에 붙는다', 'unavailable', undefined, { code: 'core.update-needed', args: {} }));
    }
    const limit = SLOW_METHODS.has(method) ? this.timing.slowRequestTimeoutMs : this.timing.requestTimeoutMs;
    const deadline = Date.now() + limit;
    const onReply = opts?.onReply as ((v: unknown) => void) | undefined;
    const onFail = opts?.onFail;
    const connection = opts?.connection;
    // 이 연결로만 보낼 요청은 그 연결이 지금 연결일 때만 받는다(끝난 연결이면 즉시, 기다리는 사이 끝나면 보내는 순간 실패).
    const outOfConnection = () => connection !== undefined && this.conn?.serial !== connection;
    if (outOfConnection()) return Promise.reject(disconnected());
    return new Promise((resolve, reject) => {
      const send = () => {
        if (!this.conn || outOfConnection()) {
          reject(disconnected());
          return;
        }
        this.conn.request(method, params, { onReply, onFail, deadline }).then((r) => resolve(r as RequestResult<M>), reject);
      };
      if (this.stateValue === 'ready') {
        send();
        return;
      }
      const waiter: Waiter = {
        connection,
        send: () => {
          clearTimeout(timer);
          send();
        },
        fail: (e) => {
          clearTimeout(timer);
          reject(e);
        },
      };
      const timer = setTimeout(() => {
        const i = this.waiters.indexOf(waiter);
        if (i >= 0) this.waiters.splice(i, 1);
        failWith({ onFail, reject }, new CoreRequestError(`${method}: core가 ${limit / 1000}초 안에 답하지 않았다`, 'timeout', undefined, { code: 'core.unresponsive', args: {} }));
      }, limit);
      this.waiters.push(waiter);
      if (this.stateValue === 'failed') this.kick();
    });
  }

  /**
   * 지금 이벤트를 주는 연결. 이벤트 처리기 안에서(동기로) 불러 그 이벤트를 낸 연결을 잡아 두고, 그 이벤트가 낳는 요청에
   * `RequestOptions.connection`으로 넘긴다. 연결이 없으면 null.
   */
  currentConnection(): ConnectionId | null {
    return this.conn?.serial ?? null;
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

  /**
   * onConnected로 알린 연결(준비 전에 이벤트를 화면에 넘긴 연결 포함)이 끝날 때 한 번. 그 연결로 core.closing을 받았을 때(내려가는 중)나 소켓이 닫혔을 때
   * 먼저 오는 쪽에서 부르고, 같은 연결에 두 번 부르지 않는다. dispose로 닫을 때는 부르지 않는다. 다시 붙어도 구독은 이어진다.
   */
  onDisconnected(handler: () => void): Disposable {
    this.disconnectedListeners.add(handler);
    return { dispose: () => this.disconnectedListeners.delete(handler) };
  }

  private announceLost(conn: Connection): void {
    if (this.announced !== conn || this.disposed) return;
    this.announced = null;
    for (const h of [...this.disconnectedListeners]) {
      try {
        h();
      } catch (e) {
        this.log(`끊김 처리기 오류: ${String(e)}`);
      }
    }
  }

  /** 연결·붙는 중인 소켓·재시도 타이머를 모두 닫는다. 그 뒤로는 serve를 띄우지 않는다. */
  dispose(): void {
    this.stateValue = 'disposed';
    this.oldWindowsGone?.();
    this.connecting?.destroy();
    this.connecting = null;
    this.conn?.close();
    this.conn = null;
    for (const s of [...this.sleeps]) {
      clearTimeout(s.timer);
      s.wake();
    }
    this.sleeps.clear();
    for (const w of this.waiters.splice(0)) w.fail(disconnected());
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

  private sleep(ms: number): Promise<void> {
    if (this.disposed) return Promise.resolve();
    return new Promise((resolve) => {
      const entry = {
        timer: setTimeout(() => {
          this.sleeps.delete(entry);
          resolve();
        }, ms),
        wake: resolve,
      };
      this.sleeps.add(entry);
    });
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
    this.oldWindowsGone?.();
    this.setState('failed');
    for (const w of this.waiters.splice(0)) w.fail(new CoreRequestError(e.message, 'unavailable', undefined, { code: 'core.start-failed', args: {} }));
    this.opts.failed(e);
  }

  private needUpdate(coreVersion: string | null): void {
    this.log(`화면이 core보다 옛 버전이다 (core ${coreVersion ?? '알 수 없음'})`);
    this.setState('update-needed');
    for (const w of this.waiters.splice(0)) w.fail(new CoreRequestError('화면을 업데이트해야 core에 붙는다', 'unavailable', undefined, { code: 'core.update-needed', args: {} }));
    this.opts.updateNeeded(coreVersion);
  }

  private dispatch = (method: string, params: unknown): void => {
    // 준비(ready) 전에 온 이벤트(알림)도 화면에 넘어간다. 그 연결이 준비 전에 끝나도 끝을 알려야, 그 이벤트로 만든
    // 것(알림 단추)이 다음 core로 가지 않는다.
    if (this.stateValue === 'connecting' && this.conn && this.announced === null) this.announced = this.conn;
    // 알린 연결이 내려가기 시작했다. 이벤트는 지금 연결에서만 오므로 그 연결의 끝으로 알린다.
    if (method === 'core.closing' && this.announced && this.announced === this.conn) this.announceLost(this.announced);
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
    if (this.disposed) return null;
    const path = typeof this.opts.sockPath === 'function' ? this.opts.sockPath() : this.opts.sockPath;
    if (!path) return null;
    const c = await Connection.open(
      path,
      this.dispatch,
      (s) => {
        this.connecting = s;
      },
      (s) => {
        if (this.connecting === s) this.connecting = null;
      },
    );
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
      if (!step) {
        this.handoverUntil = null;
        // 다른 화면이 core를 바꾸는 중: 새 core는 그 화면이 띄우므로 설치도 띄우기도 하지 않고 다시 붙어 보기만 한다
        // (spec/03 2.2절 3단계). 한도 안에 못 붙으면 2.1절대로 띄운다.
        if (this.passiveUntil !== null && Date.now() < this.passiveUntil) {
          await this.sleep(this.timing.retryMs);
          continue;
        }
        this.passiveUntil = null;
        step = await this.bringUp();
      }
      if (step === 'stop') return;
      if (step === 'retry') continue;
      this.oldWindowsGone?.(); // 다른 창이 옮기고 core를 띄웠다
      step.serial = ++this.connectionCount;
      this.conn = step;
      const result = await this.handshake(step);
      if (result === 'stop') return;
      if (result === 'ready') await step.closed;
      if (this.conn === step) this.conn = null;
      if (this.disposed) return;
      this.announceLost(step);
      // 이 연결로만 보내기로 한 대기 요청은 다음 연결로 넘기지 않고 끊김으로 끝낸다.
      for (const w of this.waiters.filter((x) => x.connection === step.serial)) {
        this.waiters.splice(this.waiters.indexOf(w), 1);
        w.fail(disconnected());
      }
      // 준비 중이든 ready 뒤든 이 연결로 교체 알림을 받았으면, 새 core는 바꾸는 화면이 띄운다(spec/03 2.2절 3단계).
      if (step.replaced) {
        this.passiveUntil = Date.now() + this.timing.connectLimitMs;
        this.log('다른 화면이 core를 바꾼다. 새 core에 다시 붙어 본다');
      } else if (result === 'ready') {
        this.log('core 연결이 끊겼다. 다시 붙는다');
      }
      if (result !== 'ready') await this.sleep(this.timing.retryMs);
    }
  }

  /** 옛 창 안내를 끝낸다. 안내한 적이 없으면 null. */
  private oldWindowsGone: (() => void) | null = null;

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
    // 설치본이 더 새것이면 그것을 띄워 붙어 본다. 붙을지는 hello가 정한다(spec/03 12.1절).
    if (outcome !== 'old-windows') this.oldWindowsGone?.();
    else if (!this.oldWindowsGone) this.opts.oldWindows(new Promise((resolve) => (this.oldWindowsGone = resolve)));
    if (outcome === 'core-running' || outcome === 'old-windows') {
      await this.sleep(this.timing.coreRunningRetryMs);
      return 'retry';
    }
    const deadline = Date.now() + this.timing.connectLimitMs;
    if (!this.serve) this.spawn();
    while (Date.now() < deadline) {
      const c = await this.open();
      if (this.disposed) return 'stop';
      if (c) return c;
      if (!this.serve && this.serveExitedAt !== null && Date.now() - this.serveExitedAt >= this.timing.respawnDelayMs) {
        this.spawn();
      }
      await this.sleep(this.timing.retryMs);
      if (this.disposed) return 'stop';
    }
    this.fail(new Error(`core를 ${this.timing.connectLimitMs / 1000}초 안에 띄우지 못했다`));
    return 'stop';
  }

  /** serve를 띄우고 끝날 때까지 쥔다. 잠금을 못 잡아 바로 끝난 serve는 respawnDelayMs 뒤 다시 띄운다(spec/03 2.1절). */
  private spawn(): void {
    const h = this.opts.spawnServe();
    this.serve = h;
    this.serveExitedAt = null;
    void h.exited.then(() => {
      if (this.serve !== h) return;
      this.serve = null;
      this.serveExitedAt = Date.now();
    });
  }

  /** hello·host.workspaces.set·core.replace에 거는 시한. */
  private deadline(): number {
    return Date.now() + this.timing.requestTimeoutMs;
  }

  private async handshake(conn: Connection): Promise<'ready' | 'retry' | 'stop'> {
    let hello: HelloResult;
    try {
      hello = (await conn.request(
        'hello',
        { client: 'host', app: this.opts.app, version: this.version!, protocol: PROTOCOL_VERSION, appVersion: this.opts.appVersion },
        { deadline: this.deadline() },
      )) as HelloResult;
    } catch (e) {
      if (e instanceof CoreRequestError && e.kind === 'version-mismatch') return this.replace(conn, e.data);
      // 교체(replace)로 내려가는 core는 다른 화면이 새 core를 띄운다 — 연결이 그 이유를 알아(`conn.replaced`) 새 core를 기다린다.
      // 일반 종료(idle)로 내려가는 core는 기다릴 새 core가 없으니 이 화면이 2.1절대로 띄운다.
      conn.close();
      if (e instanceof CoreRequestError && (e.kind === 'closing' || e.kind === 'disconnected' || e.kind === 'timeout')) return 'retry';
      this.fail(e instanceof Error ? e : new Error(String(e)));
      return 'stop';
    }

    this.scratchpad = hello.scratchpadPath;
    const paths = this.workspacePaths === 'scratchpad' ? (hello.scratchpadPath ? [hello.scratchpadPath] : []) : this.workspacePaths;
    let workspaces: HostWorkspace[] = [];
    if (paths.length > 0) {
      try {
        const r = (await conn.request(
          'host.workspaces.set',
          { workspaces: paths },
          { deadline: this.deadline() },
        )) as HostWorkspacesSetResult;
        workspaces = r.workspaces;
      } catch (e) {
        if (e instanceof CoreRequestError && (e.kind === 'disconnected' || e.kind === 'timeout' || e.kind === 'closing')) {
          conn.close();
          return 'retry';
        }
        this.log(`host.workspaces.set 실패: ${String(e)}`);
      }
    }
    if (this.disposed) {
      conn.close();
      return 'stop';
    }
    // 준비 중 교체 알림을 받았으면 내려가는 core다. ready로 공개하지 않고 교체 대기(run)로 간다.
    if (conn.replaced) {
      conn.close();
      return 'retry';
    }
    this.workspaceResults = workspaces;
    this.passiveUntil = null;
    this.handoverUntil = null;
    this.setState('ready');
    const info: ConnectedInfo = {
      hostId: hello.hostId ?? '',
      coreVersion: hello.coreVersion,
      platform: hello.platform,
      workspaces,
      reconnect: this.everConnected,
    };
    this.everConnected = true;
    this.log(`core ${hello.coreVersion}에 붙었다${info.reconnect ? ' (다시 붙음)' : ''}`);
    this.announced = conn;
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
    const older = coreVersion !== null && compareVersions(this.version!, coreVersion) < 0;
    let running = data?.runningSessions ?? 0;
    // 창을 닫았다가 바로 열면 앞 화면이 쓰던 core가 아직 내려가지 않았을 수 있다(2.1절의 유예, 앞 세션 끝내기).
    // 사용자를 부를 일이면 그 core가 스스로 내려갈 시간을 먼저 준다. 이 화면이 띄운 core라면 다시 띄워도 같으므로 바로 간다.
    this.handoverUntil ??= Date.now() + this.timing.handoverLimitMs;
    const own = this.serve !== null;
    if (!own && Date.now() < this.handoverUntil && (older || running > 0)) {
      conn.close();
      return 'retry';
    }
    if (older) {
      this.needUpdate(coreVersion);
      if (own) {
        conn.close();
        return 'stop';
      }
      // 다른 화면이 붙들고 있다. 그 core가 내려가면 이 연결이 닫히고 처음부터 다시 붙는다(spec/03 2.2절).
      await conn.closed;
      return 'retry';
    }
    for (;;) {
      if (running > 0) {
        this.setState('waiting');
        // 질문 창이 떠 있는 사이 연결이 닫히면(다른 화면이 교체를 끝냄) 답을 기다리지 않고 처음부터 한다. 늦은 답은 버린다.
        const answer = await Promise.race([this.opts.confirmReplace(running), conn.closed.then(() => null)]);
        if (this.disposed) {
          conn.close();
          return 'stop';
        }
        if (answer === null) {
          this.log('교체 질문 중 옛 core 연결이 닫혔다. 다시 붙는다');
          return 'retry';
        }
        if (!answer) {
          // 미루면 붙지 않고 기다린다. 옛 core가 내려가면 이 연결이 닫히고 처음부터 다시 한다.
          this.log(`옛 core ${coreVersion ?? ''} 교체를 미뤘다. 옛 core가 내려가길 기다린다`);
          await conn.closed;
          return 'retry';
        }
      }
      try {
        await conn.request('core.replace', { expectedSessions: running }, { deadline: this.deadline() });
        this.log(`옛 core ${coreVersion ?? ''}를 내렸다`);
        await conn.closed;
        return 'retry';
      } catch (e) {
        if (e instanceof CoreRequestError && e.kind === 'sessions-changed') {
          running = e.data?.runningSessions ?? running;
          continue;
        }
        conn.close();
        // 다른 화면이 먼저 바꿔 내려가는 중(closing)·끊김·무응답은 다시 붙기로, 그 밖의 오류는 실패로 끝낸다.
        if (e instanceof CoreRequestError && (e.kind === 'closing' || e.kind === 'disconnected' || e.kind === 'timeout')) {
          await conn.closed;
          return 'retry';
        }
        this.fail(e instanceof Error ? e : new Error(String(e)));
        return 'stop';
      }
    }
  }
}
