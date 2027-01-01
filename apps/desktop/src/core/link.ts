// core 연결의 화면 쪽(계획 3.2절). 백엔드 `core_link`가 붙기·교체·대기·시한을 맡고, 여기는 채널 메시지를 받아 요청 답을 잇고
// 이벤트를 나눠 주며 세션 붙기(attachSession)를 맡는다. Tauri에 붙인 것은 client.ts다(시험은 가짜 백엔드로 이 파일을 쓴다).
//
// 한 세션의 open·다시 열기·detach·resize·focus는 그 세션의 대기열 하나로 차례로 흐른다(앞 것의 답 뒤에 다음 것을 보낸다).
// 공개 request로는 session.open·create·detach를 보낼 수 없다. 세대(문서 세대·연결 epoch·붙기 번호 openGen)는 값을 넘기는
// 순간 고정해 그 세대로만 처리한다.
//
// 화면이 지킬 약속 두 가지의 자리가 여기 있다(익스텐션 coreApi.ts와 같다).
//   1. resync 문(spec/03 7.3절): session.resync(core)나 resync(백엔드, 그리지 않은 출력 4MiB 초과)를 받은 세션의 출력은
//      그 세션의 session.open 답을 받을 때까지 넘기지 않는다. 문은 답의 snapshot을 적용한 순간(그 뒤 줄의 출력보다 먼저) 열린다.
//      open이 시한으로 실패하거나 snapshot 처리기가 던지면 그 세션의 문은 닫힌 채 둔다.
//   2. snapshot.seq 이하인 출력은 그 snapshot에 이미 들어 있으므로 세션 붙기 처리기에 넘기지 않는다.
import { createSignal, type Accessor } from 'solid-js';
import type {
  ErrorData,
  Event,
  HostWorkspacesSetResult,
  MethodName,
  Platform,
  RequestParams,
  RequestResult,
  SessionCreateParams,
  Snapshot,
  Text,
} from '@ergane/ui/protocol';
import { errorSentence } from '../i18n';

export type ConnState = 'connecting' | 'ready' | 'confirm-replace' | 'waiting-replace' | 'old-windows' | 'update-needed' | 'failed';

export interface Conn {
  /** 연결마다 1씩 는다. 알림 단추는 그 알림을 낸 연결의 epoch로 보낸다(on 처리기의 두 번째 인자). */
  epoch: number;
  state: ConnState;
  /** 복구 실패로 읽기 전용인 core의 사유. */
  readOnly?: string;
  /** confirm-replace·waiting-replace: 바꾸면 끝나는 세션 수. */
  runningSessions?: number;
  /** ready·update-needed: core 버전. */
  coreVersion?: string;
  /** ready: '폴더 없음' 워크스페이스 폴더(core가 hello로 준 값, spec/02 2.9절). */
  scratchpadPath?: string;
  /** ready: 이 연결의 core가 도는 기기와 Windows 빌드 번호. */
  platform?: Platform;
  /** confirm-replace: answerReplace에 줄 질문 id. */
  questionId?: string;
  /** failed: 사유. */
  error?: string;
}

export type EventMethod = Event['method'];
export type EventParams<M extends EventMethod> = Extract<Event, { method: M }> extends { params: infer P } ? P : undefined;

/** 세션 붙기·떼기. attachSession·SessionAttach로만 보낸다. */
type ControlMethod = 'session.open' | 'session.create' | 'session.detach';
/** 공개 request로 보낼 수 있는 메서드. */
export type PublicMethod = Exclude<MethodName, ControlMethod>;
const CONTROL: ReadonlySet<string> = new Set<ControlMethod>(['session.open', 'session.create', 'session.detach']);

export type ChannelMessage =
  | ({ type: 'state' } & Omit<Conn, 'error'> & { error?: { kind: string; message: string; text?: Text } })
  /** session.open·create 답에는 그 붙기의 번호(openGen)가 실린다. ack는 이 번호로 보낸다. */
  | { type: 'reply'; reqId: number; result: unknown; openGen?: number }
  | { type: 'error'; reqId: number; error: { kind: string; message: string; text?: Text; data?: ErrorData } }
  | { type: 'event'; epoch: number; method: string; params?: unknown }
  | { type: 'workspaces'; epoch: number; result: HostWorkspacesSetResult }
  | { type: 'resync'; sessionId: string }
  /** 시한으로 끝난 open·create가 그 연결(epoch)에서 늦게 성공해 붙었다(붙기 번호 openGen). 붙은 화면이 없으면 떼 달라고 한다. */
  | { type: 'late'; epoch: number; sessionId: string; openGen: number };

/**
 * `core_link_*` 명령. 문서 세대(`generation`)는 백엔드가 발급하고, 지난 세대의 명령은 백엔드가 버린다(subscribe·request·
 * setWorkspaces는 `data.reason: 'generation'` 오류로 알린다. 화면은 세대를 다시 받아 한 번 다시 건다).
 */
export interface Backend {
  /** 이 문서의 세대. */
  generation(): Promise<number>;
  /** 채널을 건다. 새 세대가 걸면 백엔드는 다시 불러온 것으로 보고 core에 새로 붙는다. */
  subscribe(generation: number, onMessage: (m: ChannelMessage) => void): Promise<void>;
  /** 채널이 걸려 있지 않으면(채널이 죽음) 실패한다 — 화면은 채널을 다시 건다. */
  request(generation: number, reqId: number, method: string, params: unknown): Promise<void>;
  answer(generation: number, questionId: string, accept: boolean): Promise<void>;
  setWorkspaces(generation: number, paths: string[], known: string[]): Promise<HostWorkspacesSetResult>;
  ack(generation: number, sessionId: string, seq: number, openGen: number): Promise<void>;
  noticeAction(generation: number, epoch: number, noticeId: string, actionId: string): Promise<void>;
  /** 늦게 성공한 붙기(`late`)를 뗀다. 그 연결·붙기 번호가 아직 그 세션의 마지막일 때만 떼고, core가 뗀 뒤에 끝난다. */
  detachLate(generation: number, epoch: number, sessionId: string, openGen: number): Promise<void>;
}

/** core가 준 오류 종류 + timeout·disconnected·unavailable·invalid + 백엔드 오류 종류. */
export class CoreError extends Error {
  constructor(
    message: string,
    readonly kind: string,
    readonly data?: ErrorData,
  ) {
    super(message);
    this.name = 'CoreError';
  }
}

/** core나 백엔드가 준 오류. 문장은 표시 언어로 만든다(spec/03 5.1절). */
function coreError(kind: string, raw: string, text: Text | undefined, data?: ErrorData): CoreError {
  return new CoreError(errorSentence(kind, raw, text), kind, data);
}

function toCoreError(e: unknown): CoreError {
  if (e instanceof CoreError) return e;
  if (typeof e === 'object' && e !== null && 'kind' in e && 'message' in e) {
    const { kind, message, data } = e as { kind: unknown; message: unknown; data?: ErrorData };
    if (typeof kind === 'string' && typeof message === 'string') return coreError(kind, message, (e as { text?: Text }).text ?? data?.text, data);
  }
  return new CoreError(e instanceof Error ? e.message : String(e), 'unavailable');
}

/** 지난 문서 세대라 백엔드가 받지 않았다. */
function isStale(e: unknown): boolean {
  return (toCoreError(e).data as { reason?: unknown } | undefined)?.reason === 'generation';
}

export interface SessionAttach {
  sessionId: string;
  snapshot: Snapshot;
  /** PTY 크기(snapshot을 받은 때). */
  cols: number;
  rows: number;
  running: boolean;
  /** 지금 붙기의 번호. snapshot과 함께 바뀐다. */
  readonly openGen: number;
  /**
   * 출력. snapshot.seq 이하는 넘기지 않는다. 처리기를 걸기 전에 온 출력은 처음 건 처리기에 넘긴다(끝난 뒤에는 넘기지 않는다).
   * `openGen`은 그 출력을 받은 붙기의 번호다. 그린 뒤 ack에 그대로 넘긴다.
   */
  onOutput(fn: (bytes: Uint8Array, seq: number, openGen: number) => void): () => void;
  /** resync(core·로컬)나 다시 붙기로 다시 열었을 때 새 snapshot. */
  onReset(fn: (a: SessionAttach) => void): () => void;
  /** 다시 열기가 실패했다(지워진 세션이면 not-found). 이 붙기는 끝났다. */
  onGone(fn: (reason: 'not-found' | 'error') => void): () => void;
  /** 그 출력을 seq까지 그렸다. `openGen`이 지금 붙기와 다르면(그 사이 다시 열었으면) 버린다. 100ms마다 한 번 이하로 알린다. */
  ack(seq: number, openGen: number): void;
  /** session.resize를 그 세션의 차례로 보내고, core가 받아들이면 그 크기를 기억한다(다시 열 때 쓴다). 1보다 작은 크기는 보내지 않는다. */
  resize(cols: number, rows: number): Promise<void>;
  /** 이 붙기를 끝낸다. 그 세션의 마지막 붙기면 core에서도 뗀다(앞 차례의 답 뒤에). */
  detach(): Promise<void>;
  /** 이 붙기를 이 화면에서만 끝낸다(core에 떼기를 보내지 않는다 — 지워진 세션, 같은 세션의 다른 붙기로 바꿀 때). */
  release(): void;
}

/** `resume`이 거짓이면 끝난 세션을 이어 띄우지 않는다(답의 `running`이 거짓이고 붙지 않는다). */
export type AttachTarget =
  | { create: SessionCreateParams }
  | { open: { sessionId: string; cols: number; rows: number; resume?: boolean } };

/** ack를 백엔드에 알리는 최소 간격. 요청 시한(기본 30초, 느린 요청 120초)은 백엔드가 잰다. */
const ACK_INTERVAL_MS = 100;

interface Pending {
  /** 백엔드가 이 요청을 접수한 문서 세대. 접수 전이면 없다. */
  generation?: number;
  resolve(v: unknown): void;
  reject(e: CoreError): void;
  /** 답을 받은 순간(그 뒤 줄보다 먼저) 부른다. 던지면 그 요청은 실패한다. */
  onReply?(v: unknown, openGen?: number): void;
  /** 오류를 받은 순간(그 뒤 줄보다 먼저) 부른다. */
  onError?(e: CoreError): void;
}

type Size = { cols: number; rows: number };

interface Attach extends SessionAttach {
  ended: boolean;
  deliver(bytes: Uint8Array, seq: number): void;
  /** 새 snapshot을 적용하고 onReset을 부른다. 처리기가 던지면 그대로 던진다. */
  apply(r: RequestResult<'session.open'>): void;
  gone(reason: 'not-found' | 'error'): void;
}

/** 한 세션의 붙기들과 그 세션의 대기열. */
interface Group {
  sessionId: string;
  attaches: Set<Attach>;
  /** 그 세션 화면의 마지막 크기. 다시 열 때 쓴다. */
  view: Size;
  /** 그 세션의 마지막 open·create 답의 붙기 번호. */
  openGen: number;
  /** 대기열의 끝. */
  tail: Promise<void>;
  /** 대기열에 있거나 진행 중인 일의 수. */
  ops: number;
  /** 다시 열어야 한다. 그 다시 열기가 대기열에 있거나 진행 중이다. open 답(또는 다시 열기의 실패)으로 풀린다. */
  reopenNeeded: boolean;
}

function decodeBase64(s: string): Uint8Array {
  const bin = atob(s);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function callEach<A extends unknown[]>(fns: Iterable<(...a: A) => void>, ...args: A): void {
  for (const fn of [...fns]) {
    try {
      fn(...args);
    } catch (e) {
      console.error('[core] 처리기 오류', e);
    }
  }
}

function addTo<T>(set: Set<T>, v: T): () => void {
  set.add(v);
  return () => void set.delete(v);
}

const noop = () => undefined;

const disconnectedError = () => coreError('disconnected', 'core 연결이 다시 붙어 답이 오지 않는다', { code: 'kind.disconnected', args: {} });

/** 보낼 수 있는 터미널 크기(1 이상). */
const validSize = (cols: number, rows: number) => cols >= 1 && rows >= 1;

/** `remote`: 다른 기기의 core. 다시 붙을 때 끊긴 사이 끝난 세션을 되살리지 않는다(spec/03 14.1절). */
export function createLink(backend: Backend, clock: { now(): number } = Date, opts: { remote?: boolean } = {}) {
  const [conn, setConn] = createSignal<Conn>({ epoch: 0, state: 'connecting' });
  const pending = new Map<number, Pending>();
  const listeners = new Map<string, Set<(p: unknown, epoch: number) => void>>();
  const readyFns = new Set<(r: { epoch: number; reconnected: boolean }) => void>();
  const workspaceFns = new Set<(r: HostWorkspacesSetResult, epoch: number) => void>();
  const resyncing = new Set<string>();
  const groups = new Map<string, Group>();
  let nextReq = 1;
  let readyEpoch = 0;
  let everReady = false;

  // ─── 채널 등록 ───
  // 이 문서의 세대(백엔드가 발급). 모든 명령에 싣는다.
  let generation = 0;
  let registered: 'pending' | 'ok' | 'failed' = 'pending';
  let registration = register();

  function register(): Promise<boolean> {
    registered = 'pending';
    const attempt: Promise<boolean> = (async () => {
      generation = await backend.generation();
      try {
        await backend.subscribe(generation, handle);
      } catch (e) {
        // 세대를 받은 뒤 거는 사이 세대가 바뀌었다(첫 로드). 한 번만 다시 받아 건다.
        if (!isStale(e)) throw e;
        generation = await backend.generation();
        await backend.subscribe(generation, handle);
      }
    })().then(
      () => {
        if (registration === attempt) {
          registered = 'ok';
          dropStalePending();
        }
        return true;
      },
      (e: unknown) => {
        if (registration === attempt) {
          registered = 'failed';
          setConn((c) => ({ ...c, state: 'failed', error: toCoreError(e).message }));
        }
        return false;
      },
    );
    return attempt;
  }

  const unregistered = () => coreError('unavailable', 'core 연결 채널을 걸지 못했다', { code: 'core.start-failed', args: {} });

  /**
   * 새 세대로 다시 등록하면 백엔드는 core에 새로 붙으므로 앞 세대에서 접수된 요청의 답은 오지 않는다. 그 요청들을 끊김으로
   * 끝낸다(그 세션의 차례가 멈추지 않게, 끊긴 open은 다시 붙을 때 다시 연다).
   */
  function dropStalePending(): void {
    for (const [reqId, p] of [...pending]) {
      if (p.generation !== undefined && p.generation !== generation) failPending(reqId, disconnectedError());
    }
  }

  function failPending(reqId: number, e: CoreError): void {
    const p = pending.get(reqId);
    if (!p) return;
    pending.delete(reqId);
    try {
      p.onError?.(e);
    } finally {
      p.reject(e);
    }
  }

  /** 채널을 건 뒤에 부른다. 등록이 실패했으면 다시 등록을 시작하고 unavailable로 실패한다(다시 등록된 뒤에만 받는다). */
  async function whenRegistered(): Promise<void> {
    if (registered === 'failed') {
      registration = register();
      throw unregistered();
    }
    if (!(await registration)) throw unregistered();
  }

  /** 채널을 건 뒤 이 문서의 세대로 명령을 보낸다. 지난 세대로 거절되면 세대를 다시 받아 한 번 다시 걸고 다시 보낸다. */
  async function withGeneration<T>(command: (generation: number) => Promise<T>): Promise<T> {
    await whenRegistered();
    const attempt = registration;
    try {
      return await command(generation);
    } catch (e) {
      if (!isStale(e)) throw e;
      if (registration === attempt) registration = register();
      await whenRegistered();
      return await command(generation);
    }
  }

  // ─── 채널 메시지 ───

  function handle(m: ChannelMessage): void {
    switch (m.type) {
      case 'state': {
        const { type: _type, error, ...c } = m;
        setConn(error ? { ...c, error: errorSentence(error.kind, error.message, error.text) } : c);
        if (c.state === 'ready' && c.epoch !== readyEpoch) {
          readyEpoch = c.epoch;
          const reconnected = everReady;
          everReady = true;
          if (reconnected) resyncing.clear();
          callEach(readyFns, { epoch: c.epoch, reconnected });
          // core가 바뀌거나 죽은 사이 열려 있던 세션은 다시 연다(spec/03 2.3절. 끝난 세션이면 core가 이어 연다).
          if (reconnected) for (const g of [...groups.values()]) requestReopen(g);
        }
        return;
      }
      case 'reply':
      case 'error': {
        const p = pending.get(m.reqId);
        if (!p) return;
        if (m.type === 'error') {
          failPending(m.reqId, coreError(m.error.kind, m.error.message, m.error.text ?? m.error.data?.text, m.error.data));
          return;
        }
        pending.delete(m.reqId);
        try {
          p.onReply?.(m.result, m.openGen);
        } catch (e) {
          p.reject(coreError('failed', `답 처리기 오류: ${e instanceof Error ? e.message : String(e)}`, undefined));
          return;
        }
        p.resolve(m.result);
        return;
      }
      case 'event':
        dispatch(m.method, m.params, m.epoch);
        return;
      case 'workspaces':
        callEach(workspaceFns, m.result, m.epoch);
        return;
      case 'resync':
        resync(m.sessionId);
        return;
      case 'late': {
        // 그 세션의 차례에서(앞의 open 뒤, 다음 open 앞) 붙은 화면이 없을 때만 뗀다.
        const g = groupFor(m.sessionId, { cols: 80, rows: 24 });
        void enqueue(g, async () => {
          if (g.attaches.size === 0) await backend.detachLate(generation, m.epoch, m.sessionId, m.openGen).catch(noop);
        });
        return;
      }
    }
  }

  function resync(sessionId: string): void {
    resyncing.add(sessionId);
    const g = groups.get(sessionId);
    if (g) requestReopen(g);
  }

  function dispatch(method: string, params: unknown, epoch: number): void {
    if (method === 'session.output') {
      const p = params as EventParams<'session.output'>;
      if (resyncing.has(p.sessionId)) return;
      callEach(listeners.get(method) ?? [], params, epoch);
      const g = groups.get(p.sessionId);
      if (g?.attaches.size) {
        const bytes = decodeBase64(p.dataBase64);
        for (const a of [...g.attaches]) a.deliver(bytes, p.seq);
      }
      return;
    }
    callEach(listeners.get(method) ?? [], params, epoch);
    if (method === 'session.resync') resync((params as EventParams<'session.resync'>).sessionId);
  }

  // ─── 요청 ───

  function send<M extends MethodName>(
    method: M,
    params: RequestParams<M>,
    hooks: Pick<Pending, 'onReply' | 'onError'> = {},
  ): Promise<RequestResult<M>> {
    const reqId = nextReq++;
    return new Promise((resolve, reject) => {
      pending.set(reqId, { resolve: resolve as (v: unknown) => void, reject, ...hooks });
      withGeneration(async (gen) => {
        await backend.request(gen, reqId, method, params);
        return gen;
      }).then(
        (gen) => {
          const p = pending.get(reqId);
          if (!p) return;
          // 접수한 사이 새 세대로 다시 등록했으면 이 요청의 답은 오지 않는다.
          if (gen === generation) p.generation = gen;
          else failPending(reqId, disconnectedError());
        },
        (e: unknown) => {
          // 백엔드가 받지 않았다(채널이 죽음). 다음 요청이 채널을 다시 건다.
          if (!isStale(e) && registered === 'ok') registered = 'failed';
          if (pending.delete(reqId)) reject(toCoreError(e));
        },
      );
    });
  }

  function request<M extends PublicMethod>(method: M, params: RequestParams<M>): Promise<RequestResult<M>> {
    if (CONTROL.has(method)) {
      return Promise.reject(new CoreError(`${method}는 attachSession·SessionAttach로 보낸다`, 'invalid'));
    }
    // 붙은 세션의 크기는 그 세션의 차례로 보낸다(진행 중인 open 뒤에).
    if (method === 'session.resize' || method === 'session.focus') {
      const p = params as RequestParams<'session.resize'>;
      if (!validSize(p.cols, p.rows)) return Promise.resolve({} as RequestResult<M>);
      const g = groups.get(p.sessionId);
      if (g) return sized(g, method, p.cols, p.rows) as unknown as Promise<RequestResult<M>>;
    }
    return send(method, params);
  }

  function on<M extends EventMethod>(method: M, fn: (p: EventParams<M>, epoch: number) => void): () => void {
    let set = listeners.get(method);
    if (!set) listeners.set(method, (set = new Set()));
    return addTo(set, fn as (p: unknown, epoch: number) => void);
  }

  // ─── 세션 대기열 ───

  function groupFor(sessionId: string, view: Size): Group {
    let g = groups.get(sessionId);
    if (!g) {
      g = { sessionId, attaches: new Set(), view, openGen: 0, tail: Promise.resolve(), ops: 0, reopenNeeded: false };
      groups.set(sessionId, g);
    }
    return g;
  }

  function cleanup(g: Group): void {
    if (g.ops === 0 && g.attaches.size === 0 && groups.get(g.sessionId) === g) groups.delete(g.sessionId);
  }

  /** 그 세션의 차례로 일을 한다. 앞 일의 결과(성공·실패)와 관계없이 다음 일은 앞 일이 끝난 뒤에 시작한다. */
  function enqueue<T>(g: Group, op: () => Promise<T>): Promise<T> {
    g.ops++;
    const run = g.tail.then(op);
    g.tail = run.then(noop, noop).then(() => {
      g.ops--;
      cleanup(g);
    });
    return run;
  }

  /**
   * 크기는 그 세션의 차례에서 보내고 core가 받아들인 뒤에 기억한다(앞 open이 덮지 않게, 거절된 크기로 다시 열지 않게).
   * 다시 열기는 마지막으로 받아들여진 크기를 쓴다. 1보다 작은 열·행(가려진 터미널의 잰 값)은 보내지 않는다.
   */
  function sized(g: Group, method: 'session.resize' | 'session.focus', cols: number, rows: number): Promise<void> {
    if (!validSize(cols, rows)) return Promise.resolve();
    return enqueue(g, async () => {
      await send(method, { sessionId: g.sessionId, cols, rows });
      g.view = { cols, rows };
    });
  }

  /**
   * 그 세션에 session.open을 보낸다. 답을 받은 순간 resync 문을 열고 그 답의 붙기 번호를 둔다. 다시 열기이거나 문이 닫혀
   * 있었으면(resync 뒤) 이 답의 snapshot을 이미 붙은 화면 모두에 적용한다. snapshot 처리기가 던지거나 시한으로 실패하면 문을 닫아 둔다.
   */
  function openInGroup(g: Group, onSnapshot: (r: RequestResult<'session.open'>) => void, reopen: boolean, resume?: boolean) {
    const sessionId = g.sessionId;
    return send(
      'session.open',
      { sessionId, ...g.view, ...(resume === false ? { resume } : {}) },
      {
        onReply: (v, openGen) => {
          const r = v as RequestResult<'session.open'>;
          const gated = resyncing.delete(sessionId);
          g.openGen = openGen ?? 0;
          try {
            if (gated || reopen) {
              g.reopenNeeded = false;
              for (const a of [...g.attaches]) a.apply(r);
            }
            onSnapshot(r);
          } catch (e) {
            resyncing.add(sessionId);
            throw e;
          }
        },
        onError: (e) => {
          if (reopen) g.reopenNeeded = false;
          if (e.kind === 'timeout') resyncing.add(sessionId);
        },
      },
    );
  }

  /** 그 세션을 다시 연다. 이미 다시 열기가 대기열에 있거나 진행 중이면 그것을 쓴다(그 답은 이 요청 뒤의 snapshot이다). */
  function requestReopen(g: Group): void {
    if (g.reopenNeeded || g.attaches.size === 0) return;
    g.reopenNeeded = true;
    void enqueue(g, async () => {
      if (!g.reopenNeeded || g.attaches.size === 0) {
        g.reopenNeeded = false;
        return;
      }
      try {
        await openInGroup(g, noop, true, opts.remote ? false : undefined);
      } catch (e) {
        failed(g, toCoreError(e).kind, true);
      }
    });
  }

  /** 그 세션의 open이 실패했다. 끊김이면 다시 붙을 때 다시 연다. */
  function failed(g: Group, kind: string, reopen: boolean): void {
    if (kind === 'disconnected') return;
    if (reopen || kind === 'failed') {
      for (const a of [...g.attaches]) a.gone(kind === 'not-found' ? 'not-found' : 'error');
    } else if (kind === 'timeout') {
      requestReopen(g);
    }
  }

  /** 붙기 하나를 그 세션에서 뺀다. 마지막 붙기면 그 세션의 차례로(앞 open의 답 뒤에) core에서 뗀다. */
  function leave(g: Group, a: Attach, detach: boolean): Promise<void> {
    g.attaches.delete(a);
    if (g.attaches.size > 0 || !detach) {
      cleanup(g);
      return Promise.resolve();
    }
    return enqueue(g, async () => {
      if (g.attaches.size === 0) await send('session.detach', { sessionId: g.sessionId });
    });
  }

  function makeAttach(g: Group, r: RequestResult<'session.open'>): Attach {
    const sessionId = g.sessionId;
    const outputFns = new Set<(bytes: Uint8Array, seq: number, openGen: number) => void>();
    const resetFns = new Set<(a: SessionAttach) => void>();
    const goneFns = new Set<(reason: 'not-found' | 'error') => void>();
    let early: [Uint8Array, number, number][] = [];
    let ack = { gen: g.openGen, seq: 0, at: -Infinity, timer: undefined as ReturnType<typeof setTimeout> | undefined };
    const resetAck = () => {
      clearTimeout(ack.timer);
      ack = { gen: g.openGen, seq: 0, at: -Infinity, timer: undefined };
    };
    const flushAck = () => {
      ack.timer = undefined;
      ack.at = clock.now();
      if (ack.gen === g.openGen) backend.ack(generation, sessionId, ack.seq, ack.gen).catch(noop);
    };
    /** 쌓인 출력·ack를 버린다. */
    const end = () => {
      a.ended = true;
      early = [];
      resetAck();
    };
    const a: Attach = {
      sessionId,
      snapshot: r.snapshot,
      cols: r.cols,
      rows: r.rows,
      running: r.running,
      get openGen() {
        return g.openGen;
      },
      ended: false,
      onOutput(fn) {
        const off = addTo(outputFns, fn);
        const queued = early;
        early = [];
        for (const [bytes, seq, gen] of queued) callEach([fn], bytes, seq, gen);
        return off;
      },
      onReset: (fn) => addTo(resetFns, fn),
      onGone: (fn) => addTo(goneFns, fn),
      ack(seq, openGen) {
        if (a.ended || openGen !== g.openGen) return;
        if (ack.gen !== openGen) resetAck();
        ack.seq = Math.max(ack.seq, seq);
        if (ack.timer !== undefined) return;
        const wait = ack.at + ACK_INTERVAL_MS - clock.now();
        if (wait <= 0) flushAck();
        else ack.timer = setTimeout(flushAck, wait);
      },
      async resize(cols, rows) {
        if (!a.ended) await sized(g, 'session.resize', cols, rows);
      },
      detach() {
        if (a.ended) return Promise.resolve();
        end();
        return leave(g, a, true);
      },
      release() {
        if (a.ended) return;
        end();
        void leave(g, a, false);
      },
      deliver(bytes, seq) {
        if (a.ended || seq <= a.snapshot.seq) return;
        if (outputFns.size === 0) early.push([bytes, seq, g.openGen]);
        else callEach(outputFns, bytes, seq, g.openGen);
      },
      apply(next) {
        a.snapshot = next.snapshot;
        a.cols = next.cols;
        a.rows = next.rows;
        a.running = next.running;
        early = [];
        resetAck();
        for (const fn of [...resetFns]) fn(a);
      },
      gone(reason) {
        if (a.ended) return;
        end();
        void leave(g, a, reason !== 'not-found').catch(noop);
        callEach(goneFns, reason);
      },
    };
    return a;
  }

  async function attachSession(o: AttachTarget): Promise<SessionAttach> {
    let attached: Attach | undefined;
    // 붙기는 답을 받은 순간(그 뒤 출력보다 먼저) 등록한다. 그 사이 온 출력은 처리기를 걸 때까지 쥐고 있다.
    if ('create' in o) {
      const view = { cols: o.create.cols, rows: o.create.rows };
      await send('session.create', o.create, {
        onReply: (v, openGen) => {
          const r = v as RequestResult<'session.create'>;
          const g = groupFor(r.sessionId, view);
          g.openGen = openGen ?? 0;
          attached = makeAttach(g, { snapshot: r.snapshot, ...view, running: true });
          g.attaches.add(attached);
        },
      });
      return attached!;
    }
    const { sessionId, cols, rows, resume } = o.open;
    const g = groupFor(sessionId, { cols, rows });
    return enqueue(g, async () => {
      g.view = { cols, rows };
      try {
        await openInGroup(
          g,
          (r) => {
            attached = makeAttach(g, r);
            g.attaches.add(attached);
          },
          false,
          resume,
        );
      } catch (e) {
        failed(g, toCoreError(e).kind, false);
        throw e;
      }
      return attached!;
    });
  }

  return {
    conn: conn as Accessor<Conn>,
    /** session.open·create·detach는 보낼 수 없다(attachSession·SessionAttach). 붙은 세션의 resize·focus는 그 세션의 차례로 간다. */
    request,
    /** core 이벤트. 처리기는 그 이벤트를 낸 연결의 epoch를 함께 받는다(알림 단추는 이 epoch로 보낸다). */
    on,
    /** 붙을 때마다(새 epoch로 ready가 될 때). 처음 붙었으면 reconnected가 거짓이다. 이미 붙은 뒤 건 처리기는 다음 붙기부터 불린다. */
    onReady(fn: (r: { epoch: number; reconnected: boolean }) => void): () => void {
      return addTo(readyFns, fn);
    },
    /** host.workspaces.set 답(처음·갱신·다시 붙음 모두, 빈 목록 포함). */
    onWorkspaces(fn: (r: HostWorkspacesSetResult, epoch: number) => void): () => void {
      return addTo(workspaceFns, fn);
    },
    async setWorkspaces(paths: string[], known: string[]): Promise<HostWorkspacesSetResult> {
      try {
        return await withGeneration((gen) => backend.setWorkspaces(gen, paths, known));
      } catch (e) {
        throw toCoreError(e);
      }
    },
    answerReplace(questionId: string, accept: boolean): void {
      whenRegistered()
        .then(() => backend.answer(generation, questionId, accept))
        .catch(noop);
    },
    noticeAction(epoch: number, noticeId: string, actionId: string): void {
      whenRegistered()
        .then(() => backend.noticeAction(generation, epoch, noticeId, actionId))
        .catch(noop);
    },
    attachSession,
  };
}

export type Link = ReturnType<typeof createLink>;
