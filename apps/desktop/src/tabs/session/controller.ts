// 세션·터미널 탭 하나의 세션 붙기(계획 3.5절 '세션 수명', 4.2·4.3절). xterm은 Screen 뒤에 있고, core 연결은 SessionDeps다.
// 익스텐션 chatPanel의 SessionTab과 같은 규칙이다.
//   - 붙기: { sessionId }면 session.open, pending이면 잰 크기로 session.create. 붙은 뒤 snapshot을 그리고 출력을 이어 그린다.
//     출력을 그리면(xterm 해석 완료) 그 seq를 ack한다(붙기 번호와 함께, 3.2절).
//   - 다시 열기(resync·다시 붙기)는 core 연결이 하고 새 snapshot이 onReset으로 온다. 다시 열지 못하면(onGone 'error') 간격을
//     늘려 가며 다시 붙는다. 지워진 세션(not-found)은 탭을 버린다.
//   - 입력: 받은 차례로 하나씩, 앞 입력의 답을 받은 뒤 다음을 보낸다. snapshot을 그리기 전에는 보내지 않는다. 다시 붙는 중
//     core가 거절한 입력은 다음 snapshot 뒤에 다시 보내고, 지금 그린 화면에서 거절된 입력(프로세스가 끝남 등)은 버린다.
//   - 크기(4.3절): 창 크기(기본 글자 크기로 들어가는 열·행)는 화면에 보이는 동안 바뀔 때만 200ms 묶어 session.resize로 알린다.
//     session.focus는 사용자가 이 터미널을 누르거나 탭을 골라 초점을 주거나 초점이 온 뒤 처음 키를 칠 때만 지금 크기와 함께 보낸다.
import type { Harness, SessionClosePlanResult, SessionCreateParams, Snapshot } from '@agentbridge/ui/protocol';
import { ownsPty, type Size } from '@agentbridge/ui/terminal';
import type { AttachTarget, SessionAttach } from '../../core/link';

/** xterm 쪽. 그리기 차례(쓰기 줄)는 이 뒤에 있다. */
export interface Screen {
  /**
   * 새 snapshot: 앞서 넣은 출력의 해석이 끝난 뒤 지우고 PTY 크기로 맞춘 다음 그린다. 다 그리면 applied를 부른다(실패하면 부르지 않는다).
   * `owned`는 이 화면이 크기 주인인가(그 PTY 크기가 이 화면이 마지막으로 알린 크기) — 주인이면 창이 바뀔 때 창 크기로 바로 그린다.
   */
  snapshot(bytes: Uint8Array, cols: number, rows: number, applied: () => void, owned: boolean): void;
  /** 출력을 넣는다. 해석이 끝나면 drawn을 부른다. */
  output(bytes: Uint8Array, drawn: () => void): void;
  /** 안내 한 줄(세션 출력이 아님). */
  text(line: string): void;
  /** PTY 크기가 바뀌었다(session.size). `owned`는 snapshot과 같다. */
  ptySize(cols: number, rows: number, owned: boolean): void;
}

export interface SessionDeps {
  attachSession(target: AttachTarget): Promise<SessionAttach>;
  input(sessionId: string, dataBase64: string): Promise<unknown>;
  focus(sessionId: string, cols: number, rows: number): Promise<unknown>;
  /** core 연결이 (다시) 붙을 때마다. 돌려받은 함수로 뗀다. */
  onReady(fn: () => void): () => void;
  setTimeout(fn: () => void, ms: number): unknown;
  clearTimeout(handle: unknown): void;
}

/** 안내 문구(i18n). */
export interface SessionTexts {
  openFailed(reason: string): string;
  exited(code: number): string;
  /** 다른 기기에서 끝난 세션. 누르면 이어 연다. */
  ended?: string;
}

export type SessionSource = { sessionId: string } | { create: Omit<SessionCreateParams, 'cols' | 'rows'> };

export interface SessionHooks {
  /** session.create 답으로 세션 id를 받았다(탭 데이터를 { sessionId }로 바꾼다). */
  assigned(sessionId: string): void;
  /** 세션이 지워졌다(not-found). 탭을 버린다. */
  removed(): void;
  /** session.create가 실패했다(pending 탭). 탭을 닫고 첫 지시를 새 세션 화면에 돌려준다. */
  createFailed(reason: string): void;
  /** 다른 기기의 세션이다. 그 기기에서 끝낸 세션을 저절로 이어 띄우지 않는다. */
  remote?: boolean;
  /** 처음 붙을 때 끝난 세션이면 이어 띄운다(사용자가 골라 연 탭). */
  resume?: boolean;
}

/** 보이지 않는 채 붙을 때(session.openTab) 쓰는 크기. 보이면 잰 크기를 알린다. */
export const HIDDEN_SIZE: Size = { cols: 80, rows: 24 };
/** 창 크기를 끄는 동안 매번 알리면 PTY가 연달아 바뀌어 하니스가 중간 폭마다 다시 그린다. 마지막 한 번만 알린다. */
export const FIT_NOTIFY_MS = 200;
/** 다시 붙기 간격(실패 횟수별). 1초부터 두 배씩 30초까지(익스텐션과 같다). */
export const retryDelay = (attempt: number): number => Math.min(30_000, 1000 * 2 ** (attempt - 1));
/** 화면 쪽 오류: core가 거절한 것이 아니다. */
const CLIENT_ERROR_KINDS: ReadonlySet<string> = new Set(['timeout', 'disconnected', 'unavailable']);

const noop = () => undefined;

function errorKind(e: unknown): string | undefined {
  const kind = (e as { kind?: unknown } | null)?.kind;
  return typeof kind === 'string' ? kind : undefined;
}

export function errorText(e: unknown): string {
  if (e instanceof Error) return e.message;
  const message = (e as { message?: unknown } | null)?.message;
  return typeof message === 'string' ? message : String(e);
}

export function decodeBase64(s: string): Uint8Array {
  const bin = atob(s);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

export function encodeUtf8Base64(s: string): string {
  const bytes = new TextEncoder().encode(s);
  let bin = '';
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(bin);
}

const sameSize = (a: Size | null, b: Size | null) => !!a && !!b && a.cols === b.cols && a.rows === b.rows;

/**
 * 입력 대기열 항목. 끌어 놓기는 받는 즉시 자리(input: null)를 잡고 경로를 받으면 채운다. focus는 그 키의 입력보다 먼저 나가고,
 * 크기는 보낼 때의 창 크기를 쓴다(기다리는 사이 바뀐 크기를 옛 크기로 덮지 않게).
 */
type Out = { input: string | null } | { focus: true; selection?: true } | { reply: string };

export class SessionController {
  sessionId: string | null;
  /** 하니스(셸) 프로세스가 돈다. session.exit을 받으면 거짓. */
  running = false;
  /** 세션이 지워졌다. */
  removed = false;
  harness: Harness | null = null;

  private readonly create: SessionSource | null;
  /** 다른 기기에서 이미 끝난 세션이라 붙지 않고 서 있다. 누르거나 치면 이어 띄운다(spec/03 14.1절). */
  private ended = false;
  /** 다음 붙기는 끝난 세션이면 이어 띄운다. */
  private resume: boolean;
  private attach: SessionAttach | null = null;
  /** 붙기·다시 그리기가 진행 중이다. 닫기는 이것이 끝난 뒤에 뗀다(종료 훅이 떼기를 기다리게). */
  private inflight: Promise<void> | null = null;
  /** 붙기를 시작했다(그 뒤로는 떨어져도 다시 붙는다). */
  private wanted = false;
  private closing: Promise<void> | null = null;
  private visible = false;
  /** 잰 창 크기(기본 글자 크기). 보이지 않거나 잴 수 없으면 null. */
  private fit: Size | null = null;
  /** core에 알린 창 크기(붙을 때 크기 포함). */
  private told: Size | null = null;
  private fitTimer: unknown = null;
  private focusSent = false;
  // snapshot을 그렸고 그 뒤 연결이 끊기지 않았다. 아니면 입력은 쌓기만 한다.
  private drawn = false;
  // 붙는 중에 온 다시 그리기 요청. 붙기가 끝나면 한 번 한다.
  private redrawAfter = false;
  // 그린 화면의 회차. 연결이 끊기면 늘어 그 전에 나간 입력의 거절을 '지금 화면의 거절'로 보지 않는다.
  private drawGen = 0;
  private outbox: Out[] = [];
  private sending = false;
  private failures = 0;
  private retryTimer: unknown = null;
  private readonly offReady: () => void;

  constructor(
    private readonly deps: SessionDeps,
    private readonly screen: Screen,
    source: SessionSource,
    private readonly hooks: SessionHooks,
    private readonly texts: SessionTexts,
  ) {
    this.resume = hooks.resume ?? false;
    this.sessionId = 'sessionId' in source ? source.sessionId : null;
    this.create = 'create' in source ? source : null;
    if ('create' in source) this.harness = source.create.harness ?? null;
    // 끊겨서 붙지 못한 채 기다리던 탭은 다시 붙자마자 붙는다.
    this.offReady = deps.onReady(() => {
      if (this.wanted && !this.attach && this.sessionId && !this.ended) this.connectNow();
    });
  }

  private get disposed(): boolean {
    return this.closing !== null;
  }

  get attached(): boolean {
    return this.attach !== null;
  }

  /** 붙는다(보이지 않아도). 이미 붙었거나 붙는 중이면 아무것도 하지 않는다. pending이면 잰 크기가 있어야 만든다. */
  start(): void {
    if (this.wanted || this.disposed) return;
    if (!this.sessionId && !this.fit) return;
    this.wanted = true;
    this.connectNow();
  }

  /** 화면에 보이는지와 지금 잰 창 크기. 보이는 동안 크기가 바뀌면 알린다(가려진 동안은 알리지 않는다). */
  layout(visible: boolean, fit: Size | null): void {
    this.visible = visible;
    this.fit = visible ? fit : this.fit;
    if (!visible) {
      this.cancelFit();
      // 탭을 골라 생긴 focus가 붙는 중이라 아직 안 나갔으면 거둔다(떠난 뒤 이 화면이 PTY 크기 주인이 되지 않게). 누르거나 키를 쳐서
      // 생긴 focus는 뒤 입력과 함께 붙잡혀 있어야 하므로 그대로 둔다.
      if (this.outbox.some((o) => 'focus' in o && o.selection)) {
        this.outbox = this.outbox.filter((o) => !('focus' in o && o.selection));
        this.focusSent = false;
      }
      return;
    }
    if (!this.attach || !fit || sameSize(fit, this.told)) {
      this.cancelFit();
      this.pump();
      return;
    }
    if (this.fitTimer !== null) this.deps.clearTimeout(this.fitTimer);
    this.fitTimer = this.deps.setTimeout(() => {
      this.fitTimer = null;
      this.tellFit();
    }, FIT_NOTIFY_MS);
    this.pump();
  }

  private cancelFit(): void {
    if (this.fitTimer !== null) this.deps.clearTimeout(this.fitTimer);
    this.fitTimer = null;
  }

  private tellFit(): void {
    const fit = this.fit;
    if (!this.attach || !this.visible || !fit || sameSize(fit, this.told)) return;
    this.told = fit;
    this.attach.resize(fit.cols, fit.rows).catch(noop);
  }

  /** 사용자가 이 터미널을 눌렀다. 이 화면이 크기 주인이 된다(spec/03 7.3절). */
  pointerFocus(): void {
    if (this.revive()) return;
    this.queueFocus();
  }

  /**
   * 사용자가 이 탭을 골라 초점을 줬다(이미 떠 있던 탭이 보이게 되며 초점을 받았다). 눌렀을 때와 같이 크기 주인이 되고 core의
   * 미확인이 풀린다. 자동 복원·백그라운드 붙기는 초점을 받지 않으므로 여기 오지 않는다.
   */
  selected(): void {
    this.queueFocus(true);
  }

  /** 사용자가 친 키를 xterm이 처리하기 전. 초점이 온 뒤 첫 키면 크기 주인이 된다(그 키의 입력보다 먼저 나간다). */
  keyFocus(): void {
    if (!this.focusSent) {
      this.queueFocus();
      return;
    }
    // 탭을 골라 이미 대기한 focus가 있으면 그 focus를 입력용으로 올린다(탭을 떠나도 거두지 않는다). 이미 나간 focus면 할 일이 없다.
    const queued = this.outbox.find((o) => 'focus' in o);
    if (queued && 'selection' in queued) delete queued.selection;
  }

  /** 터미널이 초점을 잃었다. */
  blurred(): void {
    this.focusSent = false;
  }

  /** 붙는 중이어도 대기열에 넣는다 — 붙은 뒤 첫 입력보다 먼저 나간다. */
  private queueFocus(selection = false): void {
    if (!this.visible || this.disposed) return;
    this.focusSent = true;
    const queued = this.outbox.find((o) => 'focus' in o);
    if (!queued) this.outbox.push(selection ? { focus: true, selection: true } : { focus: true });
    // 누르거나 키를 친 focus가 겹치면 그 focus는 탭을 떠나도 거두지 않는다.
    else if (!selection && 'selection' in queued) delete queued.selection;
    this.pump();
  }

  /** 사용자 입력(xterm onData). */
  input(data: string): void {
    if (this.disposed || !data) return;
    // 깨우는 키는 세션에 넣지 않는다.
    if (this.revive()) return;
    this.outbox.push({ input: data });
    this.wake();
    this.pump();
  }

  /**
   * 대기열에 자리를 잡는다(끌어 놓기를 받은 순간). 돌려받은 함수로 채우기 전까지 뒤 입력은 그 자리 뒤에서 기다린다.
   * 빈 글로 채우면 자리를 뺀다.
   */
  reserve(): (data: string) => void {
    const slot: Out = { input: null };
    if (!this.disposed) this.outbox.push(slot);
    let filled = false;
    return (data) => {
      if (filled) return;
      filled = true;
      if (data) slot.input = data;
      else this.outbox = this.outbox.filter((o) => o !== slot);
      this.wake();
      this.pump();
    };
  }

  /** core 연결이 끊겼다. 다시 붙어 새 snapshot을 그릴 때까지 입력을 보내지 않는다(적용 중인 snapshot의 완료도 무효). */
  connectionLost(): void {
    this.drawn = false;
    this.drawGen += 1;
  }

  /**
   * 터미널 응답(커서 위치 응답 등 — 사용자 키가 아닌 xterm onData). snapshot을 적용한 뒤에는 focus의 크기 측정이나 끌어 놓기
   * 자리를 기다리지 않고 보낸다.
   */
  reply(data: string): void {
    if (this.disposed || !data) return;
    this.outbox.push({ reply: data });
    this.pump();
  }

  /** session.size. */
  onSize(cols: number, rows: number): void {
    this.screen.ptySize(cols, rows, ownsPty({ cols, rows }, this.told));
  }

  /** session.exit. 탭은 남는다. */
  onExit(code: number): void {
    this.running = false;
    if (this.hooks.remote && this.attach) {
      this.park(this.attach);
      return;
    }
    this.screen.text(this.texts.exited(code));
  }

  /** session.removed. 닫을 때 core에서 떼지 않는다(지워진 세션이다). */
  onRemoved(): void {
    this.removed = true;
  }

  /**
   * 떼고 멈춘다(탭을 닫음·앱 종료). 붙는 중이면 그 붙기가 끝난 뒤 뗀다. 지워진 세션이면 core에 떼기를 보내지 않고 이 화면에서만
   * 정리한다. 여러 번 불러도 같은 작업을 돌려준다.
   */
  dispose(): Promise<void> {
    if (this.closing) return this.closing;
    this.offReady();
    this.cancelFit();
    if (this.retryTimer !== null) this.deps.clearTimeout(this.retryTimer);
    this.retryTimer = null;
    this.outbox = [];
    this.closing = (async () => {
      await this.inflight;
      const a = this.attach;
      this.attach = null;
      if (a) await this.leave(a);
    })();
    return this.closing;
  }

  private leave(a: SessionAttach): Promise<void> {
    if (this.removed) {
      a.release();
      return Promise.resolve();
    }
    return a.detach().catch(noop);
  }

  /** 서 있는 탭(다시 붙기를 기다림)을 입력이 깨운다. 그 snapshot 뒤에 쌓인 입력이 나간다. */
  private wake(): void {
    if (this.wanted && !this.attach && !this.inflight && this.sessionId && !this.ended) this.connectNow();
  }

  private connectNow(): void {
    if (this.retryTimer !== null) this.deps.clearTimeout(this.retryTimer);
    this.retryTimer = null;
    if (this.inflight || this.attach || this.disposed || this.removed) return;
    this.inflight = this.connect().finally(() => {
      this.inflight = null;
      this.runPendingRedraw();
    });
  }

  private async connect(): Promise<void> {
    const size = this.fit ?? HIDDEN_SIZE;
    const creating = this.sessionId === null && this.create !== null;
    try {
      const target: AttachTarget =
        this.sessionId !== null
          ? { open: { sessionId: this.sessionId, ...size, ...(this.hooks.remote && !this.resume ? { resume: false } : {}) } }
          : { create: { ...(this.create as { create: Omit<SessionCreateParams, 'cols' | 'rows'> }).create, ...size } };
      const a = await this.deps.attachSession(target);
      if (this.sessionId === null) {
        this.sessionId = a.sessionId;
        this.hooks.assigned(a.sessionId);
      }
      if (this.disposed) {
        await this.leave(a);
        return;
      }
      this.resume = false;
      if (!a.running) {
        this.park(a);
        return;
      }
      this.told = size;
      this.failures = 0;
      this.wire(a);
      // 붙는 사이 창 크기가 바뀌었으면 알린다.
      this.tellFit();
    } catch (e) {
      if (this.disposed) return;
      if (creating) {
        // 시한으로 실패했으면 core에서는 늦게 세션이 생겼을 수 있지만 이 탭은 그 세션을 알아볼 길이 없다.
        this.wanted = false;
        this.hooks.createFailed(errorText(e));
        return;
      }
      this.failed(errorKind(e), errorText(e));
    }
  }

  /** 끝난 세션이다: 떼고, 그려져 있던 화면을 둔 채 서 있는다. */
  private park(a: SessionAttach): void {
    this.attach = null;
    this.drawn = false;
    this.running = false;
    this.ended = true;
    this.outbox = [];
    a.detach().catch(noop);
    if (this.texts.ended) this.screen.text(this.texts.ended);
  }

  /** 서 있던 끝난 세션을 사용자가 눌렀다. 이어 띄운다. */
  private revive(): boolean {
    if (!this.ended || this.disposed) return false;
    this.ended = false;
    this.resume = true;
    this.connectNow();
    return true;
  }

  /** 붙기를 지금 것으로 삼고 snapshot을 그린 뒤 출력을 잇는다. 처리기는 그 붙기가 지금 것일 때만 돈다. */
  private wire(a: SessionAttach): void {
    this.attach = a;
    a.onReset((r) => {
      if (this.attach !== a) return;
      if (r.running) this.draw(r);
      else this.park(a);
    });
    a.onGone((reason) => {
      if (this.attach === a) this.gone(reason);
    });
    this.draw(a);
    a.onOutput((bytes, seq, openGen) => {
      if (this.attach === a) this.screen.output(bytes, () => a.ack(seq, openGen));
    });
  }

  /**
   * 그린 화면을 믿을 수 없다(xterm 쓰기 실패). 같은 세션에 새로 붙어 새 snapshot을 받은 뒤 앞 붙기를 뗀다 — 앞 붙기를 먼저
   * 떼면 이 화면이 그 세션의 마지막 화면일 때 세션이 끝난다. 실패하면 앞 붙기를 그대로 두고 간격을 두어 다시 한다.
   */
  redraw(): void {
    const old = this.attach;
    const sessionId = this.sessionId;
    if (this.disposed) return;
    if (this.inflight) {
      // 붙는 중(첫 snapshot을 그리다 실패한 경우 등)에 온 요청은 버리지 않고 붙기가 끝난 뒤 한 번 한다.
      this.redrawAfter = true;
      return;
    }
    if (!old || !sessionId) return;
    this.attach = null;
    this.drawn = false;
    const size = this.told ?? this.fit ?? HIDDEN_SIZE;
    this.inflight = (async () => {
      let next: SessionAttach | null = null;
      try {
        next = await this.deps.attachSession({ open: { sessionId, ...size } });
      } catch {
        // 앞 붙기를 그대로 쓴다.
      }
      if (next && this.disposed) {
        // 닫는 중: 둘 다 떼되, 마지막 떼기가 세션을 끝내도록 새 것을 뒤에.
        old.release();
        await this.leave(next);
        return;
      }
      if (!next) {
        if (this.disposed) {
          this.attach = old;
          return;
        }
        // 새 snapshot을 적용하기 전에는 입력을 보내지 않는다(그린 화면을 믿을 수 없다). 간격을 두어 다시 한다.
        this.attach = old;
        this.failures += 1;
        this.retryTimer = this.deps.setTimeout(() => {
          this.retryTimer = null;
          this.redraw();
        }, retryDelay(this.failures));
        return;
      }
      this.failures = 0;
      this.wire(next);
      old.release();
    })().finally(() => {
      this.inflight = null;
      this.runPendingRedraw();
      this.pump();
    });
  }

  private runPendingRedraw(): void {
    if (!this.redrawAfter) return;
    this.redrawAfter = false;
    this.redraw();
  }

  /** 새 snapshot을 그린다. 입력은 그 snapshot이 화면에 다 반영된 뒤에 푼다(그 사이 연결이 끊기거나 새 snapshot이 오면 풀지 않는다). */
  private draw(a: { snapshot: Snapshot; cols: number; rows: number; running: boolean }): void {
    this.running = a.running;
    this.drawn = false;
    const gen = ++this.drawGen;
    this.screen.snapshot(
      decodeBase64(a.snapshot.dataBase64),
      a.cols,
      a.rows,
      () => {
        if (gen !== this.drawGen || this.disposed) return;
        this.drawn = true;
        this.pump();
      },
      ownsPty({ cols: a.cols, rows: a.rows }, this.told),
    );
  }

  private gone(reason: 'not-found' | 'error'): void {
    this.attach = null;
    this.drawn = false;
    if (this.disposed) return;
    this.failed(reason === 'not-found' ? 'not-found' : undefined, '');
  }

  /** 붙지 못했다. 지워졌으면 탭을 버리고, 끊김이면 다시 붙을 때 붙고, 그 밖은 간격을 늘려 가며 다시 붙는다. */
  private failed(kind: string | undefined, reason: string): void {
    if (kind === 'not-found') {
      this.removed = true;
      this.hooks.removed();
      return;
    }
    if (this.failures === 0) this.screen.text(this.texts.openFailed(reason));
    this.failures += 1;
    if (kind === 'disconnected') return;
    this.retryTimer = this.deps.setTimeout(() => {
      this.retryTimer = null;
      this.connectNow();
    }, retryDelay(this.failures));
  }

  /** 보낼 수 있는 항목인가: 채워진 입력, 잴 크기가 있는 focus, 터미널 응답. */
  private sendable(o: Out): boolean {
    if ('input' in o) return o.input !== null;
    if ('focus' in o) return !!this.fit && this.visible;
    return true;
  }

  private drop(o: Out): void {
    const i = this.outbox.indexOf(o);
    if (i >= 0) this.outbox.splice(i, 1);
  }

  // 맨 앞 항목을 보낸다. 맨 앞이 채워지지 않은 끌어 놓기 자리나 크기를 기다리는 focus면 그 뒤 사용자 입력도 기다리고, 터미널
  // 응답만 먼저 보낸다. focus는 그 순간의 창 크기로 보내고 답과 관계없이 뺀다.
  // 입력·응답은 답에 따라:
  //   - 받음: 빼고 다음으로.
  //   - core가 거절했고 그 뒤 다시 그렸거나 연결이 끊겼다(다시 붙는 사이 나가 core가 받지 않은 것): 남겨 두고 다음 snapshot 뒤에
  //     다시 보낸다.
  //   - 지금 그린 화면에서 core가 거절함(프로세스가 끝남 등): 버리고 다음으로.
  //   - core가 내려가는 중(closing): 받지 않았으므로 남겨 두고 다시 그릴 때까지 멈춘다.
  //   - 끊긴 연결·시한: 들어갔는지 알 수 없어 다시 보내지 않는다. 끊김이면 다시 그릴 때까지 멈춘다.
  private pump(): void {
    const sessionId = this.sessionId;
    if (this.sending || !sessionId || !this.attach || !this.drawn || this.disposed) return;
    const head = this.outbox[0];
    if (!head) return;
    const item = this.sendable(head) ? head : this.outbox.find((o) => 'reply' in o);
    if (!item) return;
    this.sending = true;
    if ('focus' in item) {
      const fit = this.fit!;
      this.told = fit;
      this.cancelFit();
      this.deps
        .focus(sessionId, fit.cols, fit.rows)
        .catch(noop)
        .finally(() => {
          this.drop(item);
          this.sending = false;
          this.pump();
        });
      return;
    }
    const data = 'reply' in item ? item.reply : (item.input as string);
    const gen = this.drawGen;
    this.deps
      .input(sessionId, encodeUtf8Base64(data))
      .then(
        () => this.drop(item),
        (e: unknown) => {
          const kind = errorKind(e);
          if (kind === 'closing') {
            this.drawn = false;
            return;
          }
          const rejected = kind !== undefined && !CLIENT_ERROR_KINDS.has(kind);
          if (rejected && !(this.drawn && gen === this.drawGen)) return;
          this.drop(item);
          if (kind === 'disconnected') this.drawn = false;
        },
      )
      .finally(() => {
        this.sending = false;
        this.pump();
      });
  }
}

// ─── 닫기 확인(spec/02 2.2절, spec/03 7.4절) — 익스텐션 closeConfirm.ts와 같은 판정 ───

export interface CloseState {
  /** 창·앱이 내려가는 중. */
  shuttingDown: boolean;
  removed: boolean;
  running: boolean;
}

/** 거짓이면 core에 묻지 않고 닫는다. */
export function closeNeedsPlan(s: CloseState): boolean {
  return !s.shuttingDown && !s.removed && s.running;
}

/** `plan`이 null이면(묻지 못함) 판정할 수 없으므로 묻지 않는다. '진행 중'이고 다른 화면이 없을 때만 묻는다. */
export function decideClose(s: CloseState, plan: SessionClosePlanResult | null): 'close' | 'ask' {
  if (!closeNeedsPlan(s) || !plan) return 'close';
  if (!plan.working || plan.otherViewers > 0) return 'close';
  return 'ask';
}
