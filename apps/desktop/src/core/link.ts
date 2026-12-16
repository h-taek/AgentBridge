// core 연결의 화면 쪽(계획 3.2절). 백엔드 `core_link`가 붙기·교체·대기·시한을 맡고, 여기는 채널 메시지를 받아 요청 답을 잇고
// 이벤트를 나눠 주며 세션 붙기(attachSession)를 맡는다. Tauri에 붙인 것은 client.ts다(시험은 가짜 백엔드로 이 파일을 쓴다).
//
// 화면이 지킬 약속 두 가지의 자리가 여기 있다(익스텐션 coreApi.ts와 같다).
//   1. resync 문(spec/03 7.3절): session.resync(core)나 resync(백엔드, 그리지 않은 출력 4MiB 초과)를 받은 세션의 출력은
//      그 세션의 session.open 답을 받을 때까지 넘기지 않는다. 문은 답의 snapshot을 적용한 순간(그 뒤 줄의 출력보다 먼저) 열린다.
//      open이 시한으로 실패하거나 snapshot 처리기가 던지면 그 세션의 문은 닫힌 채 둔다. 다시 열기는 세션마다 하나씩만 한다.
//   2. snapshot.seq 이하인 출력은 그 snapshot에 이미 들어 있으므로 세션 붙기 처리기에 넘기지 않는다.
import { createSignal, type Accessor } from 'solid-js';
import type {
  ErrorData,
  Event,
  HostWorkspacesSetResult,
  MethodName,
  RequestParams,
  RequestResult,
  SessionCreateParams,
  Snapshot,
} from '@agentbridge/ui/protocol';

export type ConnState = 'connecting' | 'ready' | 'confirm-replace' | 'waiting-replace' | 'update-needed' | 'failed';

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
  /** confirm-replace: answerReplace에 줄 질문 id. */
  questionId?: string;
  /** failed: 사유. */
  error?: string;
}

export type EventMethod = Event['method'];
export type EventParams<M extends EventMethod> = Extract<Event, { method: M }> extends { params: infer P } ? P : undefined;

export type ChannelMessage =
  | ({ type: 'state' } & Conn)
  /** session.open·create 답에는 그 붙기의 번호(openGen)가 실린다. ack는 이 번호로 보낸다. */
  | { type: 'reply'; reqId: number; result: unknown; openGen?: number }
  | { type: 'error'; reqId: number; error: { kind: string; message: string; data?: ErrorData } }
  | { type: 'event'; epoch: number; method: string; params?: unknown }
  | { type: 'workspaces'; epoch: number; result: HostWorkspacesSetResult }
  | { type: 'resync'; sessionId: string };

/** `core_link_*` 명령. */
export interface Backend {
  /** 이 문서(`doc`)의 채널을 건다. 다른 문서가 걸면 백엔드는 다시 불러온 것으로 보고 core에 새로 붙는다. */
  subscribe(doc: string, onMessage: (m: ChannelMessage) => void): Promise<void>;
  request(reqId: number, method: string, params: unknown): Promise<void>;
  answer(questionId: string, accept: boolean): Promise<void>;
  setWorkspaces(paths: string[]): Promise<HostWorkspacesSetResult>;
  ack(sessionId: string, seq: number, openGen: number): Promise<void>;
  noticeAction(epoch: number, noticeId: string, actionId: string): Promise<void>;
}

/** core가 준 오류 종류 + timeout·disconnected·unavailable + 백엔드 오류 종류. */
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

function toCoreError(e: unknown): CoreError {
  if (e instanceof CoreError) return e;
  if (typeof e === 'object' && e !== null && 'kind' in e && 'message' in e) {
    const { kind, message, data } = e as { kind: unknown; message: unknown; data?: ErrorData };
    if (typeof kind === 'string' && typeof message === 'string') return new CoreError(message, kind, data);
  }
  return new CoreError(e instanceof Error ? e.message : String(e), 'unavailable');
}

export interface SessionAttach {
  sessionId: string;
  snapshot: Snapshot;
  /** PTY 크기(snapshot을 받은 때). */
  cols: number;
  rows: number;
  running: boolean;
  /** 출력. snapshot.seq 이하는 넘기지 않는다. 처리기를 걸기 전에 온 출력은 처음 건 처리기에 넘긴다(끝난 뒤에는 넘기지 않는다). */
  onOutput(fn: (bytes: Uint8Array, seq: number) => void): () => void;
  /** resync(core·로컬)나 다시 붙기로 다시 열었을 때 새 snapshot. */
  onReset(fn: (a: SessionAttach) => void): () => void;
  /** 다시 열기가 실패했다(지워진 세션이면 not-found). 이 붙기는 끝났다. */
  onGone(fn: (reason: 'not-found' | 'error') => void): () => void;
  /** 그 세션 출력을 seq까지 그렸다. 100ms마다 한 번 이하로 백엔드에 알린다. 다시 열면 처음부터 센다. */
  ack(seq: number): void;
  /** session.resize를 보내고 그 크기를 기억한다(다시 열 때 쓴다). session.focus의 크기도 request로 보내면 기억한다. */
  resize(cols: number, rows: number): Promise<void>;
  detach(): Promise<void>;
}

export type AttachTarget = { create: SessionCreateParams } | { open: { sessionId: string; cols: number; rows: number } };

/** ack를 백엔드에 알리는 최소 간격. 요청 시한(기본 30초, 느린 요청 120초)은 백엔드가 잰다. */
const ACK_INTERVAL_MS = 100;

interface Pending {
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
  openGen: number;
  deliver(bytes: Uint8Array, seq: number): void;
  /** 새 snapshot을 적용하고 onReset을 부른다. 처리기가 던지면 그대로 던진다. */
  apply(r: RequestResult<'session.open'>, openGen: number): void;
  /** 등록을 풀고 쌓인 출력·ack를 버린다. */
  end(): void;
  gone(reason: 'not-found' | 'error'): void;
}

/** 한 세션의 붙기들. 다시 열기는 세션마다 하나씩만 하고, 크기는 그 세션 화면의 마지막 크기다. */
interface Group {
  attaches: Set<Attach>;
  view: Size;
  reopening: boolean;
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

export function createLink(backend: Backend, clock: { now(): number } = Date) {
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
  // 이 문서의 id. 백엔드는 다른 문서가 채널을 걸면 다시 불러온 것으로 본다.
  const doc = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
  let registered: 'pending' | 'ok' | 'failed' = 'pending';
  let registration = register();

  function register(): Promise<boolean> {
    registered = 'pending';
    return backend.subscribe(doc, handle).then(
      () => {
        registered = 'ok';
        return true;
      },
      (e: unknown) => {
        registered = 'failed';
        setConn((c) => ({ ...c, state: 'failed', error: toCoreError(e).message }));
        return false;
      },
    );
  }

  const unregistered = () => new CoreError('core 연결 채널을 걸지 못했다', 'unavailable');

  /** 채널을 건 뒤에 부른다. 등록이 실패했으면 다시 등록을 시작하고 unavailable로 실패한다(다시 등록된 뒤에만 받는다). */
  async function whenRegistered(): Promise<void> {
    if (registered === 'failed') {
      registration = register();
      throw unregistered();
    }
    if (!(await registration)) throw unregistered();
  }

  // ─── 채널 메시지 ───

  function handle(m: ChannelMessage): void {
    switch (m.type) {
      case 'state': {
        const { type: _type, ...c } = m;
        setConn(c);
        if (c.state === 'ready' && c.epoch !== readyEpoch) {
          readyEpoch = c.epoch;
          const reconnected = everReady;
          everReady = true;
          if (reconnected) resyncing.clear();
          callEach(readyFns, { epoch: c.epoch, reconnected });
          // core가 바뀌거나 죽은 사이 열려 있던 세션은 다시 연다(spec/03 2.3절. 끝난 세션이면 core가 이어 연다).
          if (reconnected) for (const sessionId of [...groups.keys()]) reopen(sessionId);
        }
        return;
      }
      case 'reply':
      case 'error': {
        const p = pending.get(m.reqId);
        if (!p) return;
        pending.delete(m.reqId);
        if (m.type === 'error') {
          const e = new CoreError(m.error.message, m.error.kind, m.error.data);
          try {
            p.onError?.(e);
          } finally {
            p.reject(e);
          }
          return;
        }
        try {
          p.onReply?.(m.result, m.openGen);
        } catch (e) {
          p.reject(new CoreError(`답 처리기 오류: ${e instanceof Error ? e.message : String(e)}`, 'failed'));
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
    }
  }

  function resync(sessionId: string): void {
    resyncing.add(sessionId);
    reopen(sessionId);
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
      whenRegistered()
        .then(() => backend.request(reqId, method, params))
        .catch((e: unknown) => {
          if (pending.delete(reqId)) reject(toCoreError(e));
        });
    });
  }

  /** session.open. snapshot을 적용한 순간 resync 문을 연다. 시한 실패·snapshot 처리기 예외면 문을 닫아 둔다. */
  function openSession(
    params: RequestParams<'session.open'>,
    onSnapshot?: (r: RequestResult<'session.open'>, openGen: number) => void,
  ) {
    return send('session.open', params, {
      onReply: (r, openGen) => {
        try {
          onSnapshot?.(r as RequestResult<'session.open'>, openGen ?? 0);
        } catch (e) {
          resyncing.add(params.sessionId);
          throw e;
        }
        resyncing.delete(params.sessionId);
      },
      onError: (e) => {
        if (e.kind === 'timeout') resyncing.add(params.sessionId);
      },
    });
  }

  function request<M extends MethodName>(method: M, params: RequestParams<M>): Promise<RequestResult<M>> {
    if (method === 'session.open') return openSession(params as RequestParams<'session.open'>) as Promise<RequestResult<M>>;
    // 그 세션 화면의 마지막 크기를 기억해 다시 열 때 쓴다.
    if (method === 'session.resize' || method === 'session.focus') {
      const p = params as RequestParams<'session.resize'>;
      const g = groups.get(p.sessionId);
      if (g) g.view = { cols: p.cols, rows: p.rows };
    }
    return send(method, params);
  }

  function on<M extends EventMethod>(method: M, fn: (p: EventParams<M>, epoch: number) => void): () => void {
    let set = listeners.get(method);
    if (!set) listeners.set(method, (set = new Set()));
    return addTo(set, fn as (p: unknown, epoch: number) => void);
  }

  // ─── 세션 붙기 ───

  const detachCore = (sessionId: string) => void send('session.detach', { sessionId }).catch(noop);

  function cleanup(sessionId: string, g: Group): void {
    if (g.attaches.size === 0 && !g.reopening && groups.get(sessionId) === g) groups.delete(sessionId);
  }

  /** 그 세션을 다시 연다. 이미 다시 여는 중이면 그 답을 쓴다(그 답의 snapshot은 그 사이 resync 뒤의 것이다). */
  function reopen(sessionId: string): void {
    const g = groups.get(sessionId);
    if (!g || g.reopening || g.attaches.size === 0) return;
    g.reopening = true;
    openSession({ sessionId, ...g.view }, (r, openGen) => {
      const live = [...g.attaches];
      // 기다리는 사이 붙기가 모두 끝났다. 닫을 때 보낸 detach보다 이 open이 core에서 늦게 처리됐을 수 있어 다시 뗀다.
      if (live.length === 0) {
        detachCore(sessionId);
        return;
      }
      for (const a of live) a.apply(r, openGen);
    }).then(
      () => {
        g.reopening = false;
        cleanup(sessionId, g);
      },
      (e: unknown) => {
        g.reopening = false;
        const kind = toCoreError(e).kind;
        // 끊겨서 실패했으면 다시 붙을 때 다시 연다.
        if (kind !== 'disconnected') {
          for (const a of [...g.attaches]) a.gone(kind === 'not-found' ? 'not-found' : 'error');
          // 늦게 붙었을 수 있는 화면 없는 세션을 뗀다.
          if (kind !== 'not-found') detachCore(sessionId);
        }
        cleanup(sessionId, g);
      },
    );
  }

  function makeAttach(sessionId: string, r: RequestResult<'session.open'>, openGen: number): Attach {
    const outputFns = new Set<(bytes: Uint8Array, seq: number) => void>();
    const resetFns = new Set<(a: SessionAttach) => void>();
    const goneFns = new Set<(reason: 'not-found' | 'error') => void>();
    let early: [Uint8Array, number][] = [];
    let ackSeq = 0;
    let ackAt = -Infinity;
    let ackTimer: ReturnType<typeof setTimeout> | undefined;
    const resetAck = () => {
      clearTimeout(ackTimer);
      ackTimer = undefined;
      ackSeq = 0;
      ackAt = -Infinity;
    };
    const flushAck = () => {
      ackTimer = undefined;
      ackAt = clock.now();
      backend.ack(sessionId, ackSeq, a.openGen).catch(noop);
    };
    const a: Attach = {
      sessionId,
      snapshot: r.snapshot,
      cols: r.cols,
      rows: r.rows,
      running: r.running,
      ended: false,
      openGen,
      onOutput(fn) {
        const off = addTo(outputFns, fn);
        const queued = early;
        early = [];
        for (const [bytes, seq] of queued) callEach([fn], bytes, seq);
        return off;
      },
      onReset: (fn) => addTo(resetFns, fn),
      onGone: (fn) => addTo(goneFns, fn),
      ack(seq) {
        if (a.ended) return;
        ackSeq = Math.max(ackSeq, seq);
        if (ackTimer !== undefined) return;
        const wait = ackAt + ACK_INTERVAL_MS - clock.now();
        if (wait <= 0) flushAck();
        else ackTimer = setTimeout(flushAck, wait);
      },
      async resize(cols, rows) {
        await request('session.resize', { sessionId, cols, rows });
      },
      async detach() {
        a.end();
        await send('session.detach', { sessionId });
      },
      deliver(bytes, seq) {
        if (a.ended || seq <= a.snapshot.seq) return;
        if (outputFns.size === 0) early.push([bytes, seq]);
        else callEach(outputFns, bytes, seq);
      },
      apply(next, gen) {
        a.snapshot = next.snapshot;
        a.cols = next.cols;
        a.rows = next.rows;
        a.running = next.running;
        a.openGen = gen;
        early = [];
        resetAck();
        for (const fn of [...resetFns]) fn(a);
      },
      end() {
        if (a.ended) return;
        a.ended = true;
        early = [];
        resetAck();
        const g = groups.get(sessionId);
        if (!g) return;
        g.attaches.delete(a);
        cleanup(sessionId, g);
      },
      gone(reason) {
        a.end();
        callEach(goneFns, reason);
      },
    };
    return a;
  }

  function addAttach(a: Attach, view: Size): void {
    let g = groups.get(a.sessionId);
    if (!g) groups.set(a.sessionId, (g = { attaches: new Set(), view, reopening: false }));
    g.view = view;
    g.attaches.add(a);
  }

  async function attachSession(o: AttachTarget): Promise<SessionAttach> {
    let attached: Attach | undefined;
    // 붙기는 답을 받은 순간(그 뒤 출력보다 먼저) 등록한다. 그 사이 온 출력은 처리기를 걸 때까지 쥐고 있다.
    if ('create' in o) {
      const view = { cols: o.create.cols, rows: o.create.rows };
      await send('session.create', o.create, {
        onReply: (v, openGen) => {
          const r = v as RequestResult<'session.create'>;
          attached = makeAttach(r.sessionId, { snapshot: r.snapshot, ...view, running: true }, openGen ?? 0);
          addAttach(attached, view);
        },
      });
    } else {
      const view = { cols: o.open.cols, rows: o.open.rows };
      await openSession(o.open, (r, openGen) => {
        attached = makeAttach(o.open.sessionId, r, openGen);
        addAttach(attached, view);
      });
    }
    return attached!;
  }

  return {
    conn: conn as Accessor<Conn>,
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
    async setWorkspaces(paths: string[]): Promise<HostWorkspacesSetResult> {
      try {
        await whenRegistered();
        return await backend.setWorkspaces(paths);
      } catch (e) {
        throw toCoreError(e);
      }
    },
    answerReplace(questionId: string, accept: boolean): void {
      whenRegistered()
        .then(() => backend.answer(questionId, accept))
        .catch(noop);
    },
    noticeAction(epoch: number, noticeId: string, actionId: string): void {
      whenRegistered()
        .then(() => backend.noticeAction(epoch, noticeId, actionId))
        .catch(noop);
    },
    attachSession,
  };
}

export type Link = ReturnType<typeof createLink>;
