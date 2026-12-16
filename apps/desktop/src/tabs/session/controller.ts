// 세션·터미널 탭 하나의 세션 붙기(계획 3.5절 '세션 수명', 4.2·4.3절). xterm은 Screen 뒤에 있고, core 연결은 SessionDeps다.
// 익스텐션 chatPanel의 SessionTab과 같은 규칙이다.
//   - 붙기: { sessionId }면 session.open, pending이면 잰 크기로 session.create. 붙은 뒤 snapshot을 그리고 출력을 이어 그린다.
//     출력을 그리면(xterm 해석 완료) 그 seq를 ack한다(붙기 번호와 함께, 3.2절).
//   - 다시 열기(resync·다시 붙기)는 core 연결이 하고 새 snapshot이 onReset으로 온다. 다시 열지 못하면(onGone 'error') 간격을
//     늘려 가며 다시 붙는다. 지워진 세션(not-found)은 탭을 버린다.
//   - 입력: 받은 차례로 하나씩, 앞 입력의 답을 받은 뒤 다음을 보낸다. snapshot을 그리기 전에는 보내지 않는다. 다시 붙는 중
//     core가 거절한 입력은 다음 snapshot 뒤에 다시 보내고, 지금 그린 화면에서 거절된 입력(프로세스가 끝남 등)은 버린다.
//   - 크기(4.3절): 창 크기(기본 글자 크기로 들어가는 열·행)는 화면에 보이는 동안 바뀔 때만 200ms 묶어 session.resize로 알린다.
//     session.focus는 사용자가 이 터미널을 누르거나 초점이 온 뒤 처음 키를 칠 때만 지금 크기와 함께 보낸다.
import type { Harness, SessionClosePlanResult, SessionCreateParams, Snapshot } from '@agentbridge/ui/protocol';
import type { Size } from '@agentbridge/ui/terminal';
import type { AttachTarget, SessionAttach } from '../../core/link';

/** xterm 쪽. 그리기 차례(쓰기 줄)는 이 뒤에 있다. */
export interface Screen {
  /** 새 snapshot: 앞서 넣은 출력의 해석이 끝난 뒤 지우고 PTY 크기로 맞춘 다음 그린다. */
  snapshot(bytes: Uint8Array, cols: number, rows: number): void;
  /** 출력을 넣는다. 해석이 끝나면 drawn을 부른다. */
  output(bytes: Uint8Array, drawn: () => void): void;
  /** 안내 한 줄(세션 출력이 아님). */
  text(line: string): void;
  /** PTY 크기가 바뀌었다(session.size). */
  ptySize(cols: number, rows: number): void;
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
  createFailed(reason: string): string;
  openFailed(reason: string): string;
  exited(code: number): string;
}

export type SessionSource = { sessionId: string } | { create: Omit<SessionCreateParams, 'cols' | 'rows'> };

export interface SessionHooks {
  /** session.create 답으로 세션 id를 받았다(탭 데이터를 { sessionId }로 바꾼다). */
  assigned(sessionId: string): void;
  /** 세션이 지워졌다(not-found). 탭을 버린다. */
  removed(): void;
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

function errorText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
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

export class SessionController {
  sessionId: string | null;
  /** 하니스(셸) 프로세스가 돈다. session.exit을 받으면 거짓. */
  running = false;
  /** 세션이 지워졌다. */
  removed = false;
  harness: Harness | null = null;

  private readonly create: SessionSource | null;
  private attach: SessionAttach | null = null;
  private attaching = false;
  /** 붙기를 시작했다(그 뒤로는 떨어져도 다시 붙는다). */
  private wanted = false;
  private disposed = false;
  private visible = false;
  /** 잰 창 크기(기본 글자 크기). 보이지 않거나 잴 수 없으면 null. */
  private fit: Size | null = null;
  /** core에 알린 창 크기(붙을 때 크기 포함). */
  private told: Size | null = null;
  private fitTimer: unknown = null;
  private focusSent = false;
  // snapshot을 그렸는가. 그 전의 입력은 쌓기만 한다.
  private drawn = false;
  private drawGen = 0;
  private outbox: string[] = [];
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
    this.sessionId = 'sessionId' in source ? source.sessionId : null;
    this.create = 'create' in source ? source : null;
    if ('create' in source) this.harness = source.create.harness ?? null;
    // 끊겨서 붙지 못한 채 기다리던 탭은 다시 붙자마자 붙는다.
    this.offReady = deps.onReady(() => {
      if (this.wanted && !this.attach && this.sessionId) this.connectNow();
    });
  }

  get attached(): boolean {
    return this.attach !== null;
  }

  /** 붙는다(보이지 않아도). 이미 붙었거나 붙는 중이면 아무것도 하지 않는다. pending이면 잰 크기가 있어야 만든다. */
  start(): void {
    if (this.wanted || this.disposed) return;
    if (!this.sessionId && !this.fit) return;
    this.wanted = true;
    void this.connect();
  }

  /** 화면에 보이는지와 지금 잰 창 크기. 보이는 동안 크기가 바뀌면 알린다(가려진 동안은 알리지 않는다). */
  layout(visible: boolean, fit: Size | null): void {
    this.visible = visible;
    this.fit = visible ? fit : this.fit;
    if (!visible) {
      this.cancelFit();
      return;
    }
    if (!this.attach || !fit || sameSize(fit, this.told)) {
      this.cancelFit();
      return;
    }
    if (this.fitTimer !== null) this.deps.clearTimeout(this.fitTimer);
    this.fitTimer = this.deps.setTimeout(() => {
      this.fitTimer = null;
      this.tellFit();
    }, FIT_NOTIFY_MS);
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
    this.sendFocus();
  }

  /** 사용자가 키를 쳤다. 초점이 온 뒤 첫 키면 크기 주인이 된다. */
  keyFocus(): void {
    if (!this.focusSent) this.sendFocus();
  }

  /** 터미널이 초점을 잃었다. */
  blurred(): void {
    this.focusSent = false;
  }

  private sendFocus(): void {
    const fit = this.fit;
    if (!this.attach || !this.sessionId || !this.visible || !fit) return;
    this.focusSent = true;
    this.told = fit;
    this.cancelFit();
    this.deps.focus(this.sessionId, fit.cols, fit.rows).catch(noop);
  }

  /** 사용자 입력(xterm onData, 끌어 놓은 경로). */
  input(data: string): void {
    if (this.disposed || !data) return;
    this.outbox.push(data);
    // 다시 붙기를 기다리며 서 있으면 입력이 깨운다. 그 snapshot 뒤에 쌓인 입력이 나간다.
    if (this.wanted && !this.attach && !this.attaching && this.sessionId) this.connectNow();
    this.pump();
  }

  /** session.size. */
  onSize(cols: number, rows: number): void {
    this.screen.ptySize(cols, rows);
  }

  /** session.exit. 탭은 남는다. */
  onExit(code: number): void {
    this.running = false;
    this.screen.text(this.texts.exited(code));
  }

  /** session.removed. */
  onRemoved(): void {
    this.removed = true;
  }

  /** 떼고 멈춘다(탭을 닫음·앱 종료). 여러 번 불러도 된다. */
  async dispose(): Promise<void> {
    if (this.disposed) return;
    this.disposed = true;
    this.offReady();
    this.cancelFit();
    if (this.retryTimer !== null) this.deps.clearTimeout(this.retryTimer);
    this.retryTimer = null;
    this.outbox = [];
    const a = this.attach;
    this.attach = null;
    if (a) await a.detach().catch(noop);
  }

  private connectNow(): void {
    if (this.retryTimer !== null) this.deps.clearTimeout(this.retryTimer);
    this.retryTimer = null;
    void this.connect();
  }

  private async connect(): Promise<void> {
    if (this.attaching || this.attach || this.disposed || this.removed) return;
    this.attaching = true;
    const size = this.fit ?? HIDDEN_SIZE;
    const creating = this.sessionId === null && this.create !== null;
    try {
      const target: AttachTarget =
        this.sessionId !== null
          ? { open: { sessionId: this.sessionId, ...size } }
          : { create: { ...(this.create as { create: Omit<SessionCreateParams, 'cols' | 'rows'> }).create, ...size } };
      const a = await this.deps.attachSession(target);
      if (this.disposed) {
        await a.detach().catch(noop);
        return;
      }
      if (this.sessionId === null) {
        this.sessionId = a.sessionId;
        this.hooks.assigned(a.sessionId);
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
        this.screen.text(this.texts.createFailed(errorText(e)));
        return;
      }
      this.failed(errorKind(e), errorText(e));
    } finally {
      this.attaching = false;
    }
  }

  /** 붙기를 지금 것으로 삼고 snapshot을 그린 뒤 출력을 잇는다. 처리기는 그 붙기가 지금 것일 때만 돈다. */
  private wire(a: SessionAttach): void {
    this.attach = a;
    a.onReset((r) => {
      if (this.attach === a) this.draw(r);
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
    if (!old || !sessionId || this.attaching || this.disposed) return;
    this.attach = null;
    this.drawn = false;
    this.attaching = true;
    const size = this.told ?? this.fit ?? HIDDEN_SIZE;
    void this.deps
      .attachSession({ open: { sessionId, ...size } })
      .then(
        (a) => {
          if (this.disposed) {
            void a.detach().catch(noop);
            return;
          }
          this.failures = 0;
          this.wire(a);
        },
        () => {
          if (this.disposed) return;
          this.attach = old;
          this.drawn = true;
          this.failures += 1;
          this.retryTimer = this.deps.setTimeout(() => {
            this.retryTimer = null;
            this.redraw();
          }, retryDelay(this.failures));
        },
      )
      .finally(() => {
        this.attaching = false;
        if (this.attach !== old) void old.detach().catch(noop);
        this.pump();
      });
  }

  private draw(a: { snapshot: Snapshot; cols: number; rows: number; running: boolean }): void {
    this.running = a.running;
    this.drawn = true;
    this.drawGen += 1;
    this.screen.snapshot(decodeBase64(a.snapshot.dataBase64), a.cols, a.rows);
    this.pump();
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
      void this.connect();
    }, retryDelay(this.failures));
  }

  // 맨 앞 입력을 보낸다. 답에 따라:
  //   - 받음: 빼고 다음으로.
  //   - core가 거절했고 그 뒤 다시 그렸거나 다시 그리는 중(다시 붙자마자 PTY가 서기 전에 나간 것): 맨 앞에 둔 채 다음 snapshot 뒤에 다시 보낸다.
  //   - 지금 그린 화면에서 core가 거절함(프로세스가 끝남 등): 버리고 다음으로.
  //   - core가 내려가는 중(closing): 받지 않았으므로 맨 앞에 둔 채 다시 그릴 때까지 멈춘다.
  //   - 끊긴 연결·시한: 들어갔는지 알 수 없어 다시 보내지 않는다. 끊김이면 다시 그릴 때까지 멈춘다.
  private pump(): void {
    const sessionId = this.sessionId;
    if (this.sending || !sessionId || !this.attach || !this.drawn || this.disposed || this.outbox.length === 0) return;
    const data = this.outbox[0];
    const gen = this.drawGen;
    this.sending = true;
    this.deps
      .input(sessionId, encodeUtf8Base64(data))
      .then(
        () => {
          this.outbox.shift();
        },
        (e: unknown) => {
          const kind = errorKind(e);
          if (kind === 'closing') {
            this.drawn = false;
            return;
          }
          const rejected = kind !== undefined && !CLIENT_ERROR_KINDS.has(kind);
          if (rejected && !(this.drawn && gen === this.drawGen)) return;
          this.outbox.shift();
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
