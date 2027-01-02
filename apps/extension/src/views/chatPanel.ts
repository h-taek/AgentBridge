// 세션 탭(spec/03 13.1절 '세션 탭'). 웹뷰 패널 하나가 core 세션 하나를 xterm으로 그린다.
//
// 나뉨:
//   - SessionTab·TabHub: core와 주고받는 탭 상태(snapshot·seq 이어 그리기, resync, 닫기 판정, 되살리기).
//     vscode 화면 API를 부르지 않아 가짜 CoreApi로 시험한다.
//   - ChatPanel: VS Code 웹뷰 패널. 탭 자리 잡기(spec/02 2.8절), 닫기 확인 창과 닫힌 자리 되살리기(2.2절), 웹뷰 HTML.
//   - registerSessionTabs: 세션 탭 명령·serializer·core 이벤트 배선.
import * as vscode from 'vscode';
import { randomBytes } from 'crypto';
import type {
  AttachmentUpload,
  Harness,
  Platform,
  SessionExitParams,
  SessionListItem,
  SessionOutputParams,
  SessionSizeParams,
  Snapshot,
} from '@ergane/ui/protocol';
import modelColors from '@ergane/assets/colors.json';
import lightColors from '@ergane/assets/colors.light.json';
import { insertion } from '@ergane/ui/mention';
import * as output from '../log/output';
import type { CoreApi } from '../core/coreApi';
import { CoreRequestError, type Disposable } from '../core/coreClient';
import { terminalFonts } from '../core/platform';
import { assetRootUri } from '../core/assetRoot';
import { sentence } from '../core/language';
import { syncIsolatedTrees } from '../core/scmView';
import { cliDisplayName } from '../shared/types';
import { timeAgo as relativeTimeAgo, relativeTimeLabels } from './sessionsViewModel';
import { closeNeedsPlan, decideClose } from './closeConfirm';
import {
  locate,
  pickGroup,
  planRestore,
  planUnlock,
  sameSpot,
  type GroupSnapshot,
  type Place,
} from './panelPlace';

const MAX_TAB_TITLE_LENGTH = 11;

function tabTitle(title: string): string {
  return title.length > MAX_TAB_TITLE_LENGTH ? title.substring(0, MAX_TAB_TITLE_LENGTH) + '…' : title;
}

/** 탭과 목록에 보일 이름: 세션 이름, 없으면 하니스 이름(spec/02 2.5절). */
function sessionLabel(item: Pick<SessionListItem, 'title' | 'model'>): string {
  return item.title || (item.model ? cliDisplayName(item.model) : vscode.l10n.t('Terminal'));
}

const noop = (): void => undefined;


// 클라이언트가 내는 오류 — core가 그 입력을 받았는지 알 수 없다.
const CLIENT_ERROR_KINDS: ReadonlySet<string> = new Set(['timeout', 'disconnected', 'unavailable']);

/** session.open이 실패한 뒤 다시 열기까지(실패 횟수별). 1초부터 두 배씩, 30초까지. */
const openRetryDelay = (attempt: number): number => Math.min(30_000, 1000 * 2 ** (attempt - 1));

// ─── 웹뷰와 주고받는 메시지 ───

export interface Size {
  cols: number;
  rows: number;
}

/** 창을 다시 열 때 탭을 되살리는 웹뷰 상태(vscode.setState). */
export interface RestoreState {
  sessionId: string;
  harness: Harness | null;
  title: string;
}

/** 호스트 → 웹뷰. `data`가 base64면 PTY 바이트다. */
export type ToWebview =
  | { type: 'platform'; platform: Platform }
  | { type: 'snapshot'; cols: number; rows: number; seq: number; data: string }
  | { type: 'output'; data: string }
  | { type: 'text'; data: string }
  | { type: 'size'; cols: number; rows: number }
  | { type: 'state'; state: RestoreState };

const HARNESSES: readonly Harness[] = ['claude', 'codex', 'agy', 'opencode', 'hermes'];

/**
 * serializer가 받은 웹뷰 상태를 읽는다. 세션 id가 없으면 null. 0.12.0 전 상태(`model`·`terminalName`)도 읽는다 —
 * 업데이트 뒤 첫 창 다시 열기에서 탭이 사라지지 않게.
 */
export function parseRestoreState(raw: unknown): RestoreState | null {
  if (!raw || typeof raw !== 'object') return null;
  const s = raw as Record<string, unknown>;
  if (typeof s.sessionId !== 'string' || !s.sessionId) return null;
  const h = s.harness ?? s.model;
  const harness = HARNESSES.includes(h as Harness) ? (h as Harness) : null;
  const title =
    typeof s.title === 'string' ? s.title : typeof s.terminalName === 'string' ? s.terminalName : '';
  return { sessionId: s.sessionId, harness, title: title || (harness ? cliDisplayName(harness) : vscode.l10n.t('Terminal')) };
}

/**
 * 웹뷰 스크립트에 그대로 들어가는 xterm 쓰기 줄(시험이 같은 원문을 돌린다). 원문에 역따옴표·역슬래시를 쓰지 않는다
 * (템플릿 문자열에 들어간다).
 *   - xterm은 write를 줄에 넣고 나중에 해석하지만 reset·resize는 바로 한다. 그래서 reset·resize(sync)는 xterm에 넘긴
 *     출력이 다 해석된 뒤(write 완료 콜백)에 돌리고, 그 뒤에 온 출력은 그 다음에 넣는다. 쓰기가 실패한 뒤에도 이미 넘긴
 *     쓰기의 완료는 계속 센다 — 새 snapshot의 reset이 그 출력보다 먼저 돌면 snapshot 위에 옛 출력이 얹힌다.
 *   - 해석을 기다리는 양이 maxParsing을 넘으면 다음 출력은 앞 출력의 해석이 끝난 뒤에 넘긴다. xterm은 기다리는 양이
 *     50MB를 넘으면 write를 거절한다.
 *   - write나 sync가 던지면 아직 넘기지 않은 것을 버리고 onFail로 새 snapshot을 청한다(호스트가 session.open). 그 snapshot이
 *     오기 전(snapshotArrived)의 실패는 한 번으로 합친다. 복구(recovered) 없이 연달아 실패하면 redrawDelayMs부터 두 배씩
 *     간격을 늘려 가며 maxRedrawDelayMs까지 청한다 — 상한 뒤에도 그 간격으로 계속 청한다(한 번 멈추면 깨진 화면이 그대로 남는다).
 *   - recovered는 snapshotArrived 뒤 실패가 없었을 때만 센다. 그 snapshot의 reset·크기 바꾸기·쓰기가 실패했으면 복구가 아니다.
 */
export const TERM_QUEUE_JS = `
    function createTermQueue(term, onFail, maxParsing, redrawDelayMs, maxRedrawDelayMs) {
      const limit = maxParsing || 8 * 1024 * 1024;
      const firstDelay = redrawDelayMs || 1000;
      const maxDelay = Math.max(firstDelay, maxRedrawDelayMs || 30000);
      let waiting = [];
      let parsing = 0;
      let asked = false;
      let failed = false;
      let streak = 0;
      let timer = null;
      function requestRedraw() {
        asked = true;
        if (onFail) onFail();
      }
      function fail() {
        waiting = [];
        failed = true;
        if (asked || timer) return;
        const delay = streak === 0 ? 0 : Math.min(firstDelay * Math.pow(2, streak - 1), maxDelay);
        streak++;
        if (delay === 0) {
          requestRedraw();
          return;
        }
        timer = setTimeout(() => {
          timer = null;
          requestRedraw();
        }, delay);
      }
      function canIssue(size) {
        return parsing === 0 || parsing + size <= limit;
      }
      function issue(data) {
        const size = data.length;
        parsing += size;
        try {
          term.write(data, () => {
            parsing -= size;
            drain();
          });
        } catch (e) {
          parsing -= size;
          fail();
        }
      }
      function drain() {
        while (waiting.length > 0) {
          const op = waiting[0];
          if (op.sync ? parsing > 0 : !canIssue(op.data.length)) return;
          waiting.shift();
          if (!op.sync) {
            issue(op.data);
            continue;
          }
          try {
            op.sync();
          } catch (e) {
            fail();
            return;
          }
        }
      }
      return {
        write(data) {
          if (waiting.length === 0 && canIssue(data.length)) issue(data);
          else waiting.push({ data: data });
        },
        sync(fn) {
          waiting.push({ sync: fn });
          drain();
        },
        snapshotArrived() {
          asked = false;
          failed = false;
        },
        recovered() {
          if (!failed) streak = 0;
        },
      };
    }`;

// ─── 탭 하나의 세션 상태 ───

/** 탭이 그리는 자리. ChatPanel이 구현한다. 닫기 확인 창이 떠 있는 동안은 붙어 있지 않다. */
export interface TabView {
  post(msg: ToWebview): void;
  setTitle(title: string): void;
  /** 확인 없이 탭을 닫는다(세션이 지워졌거나 없다). */
  close(): void;
  /** 새 세션의 id를 받았다. */
  sessionAssigned?(sessionId: string): void;
}

export interface CloseContext {
  shuttingDown: boolean;
  askDisabled: boolean;
  /** 확인 창. 참이면 닫는다. */
  ask(title: string): Promise<boolean>;
}

const errorText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

/** 웹뷰 없이 붙을 때 쓰는 크기. 웹뷰가 서면 잰 크기로 다시 연다. */
const HELD_SIZE: Size = { cols: 80, rows: 24 };

export class SessionTab {
  sessionId: string | undefined;
  harness: Harness | null;
  title: string;
  /** 세션의 작업 폴더(session.list). 첨부 경로를 줄여 쓰는 데 쓴다. */
  cwd: string | undefined;
  /** 고정된 세션이다. 탭을 닫으면 묻지 않고 다시 연다(spec/02 2.2절). */
  pinned = false;
  /** 하니스 프로세스가 돈다. */
  running = false;
  /** 세션이 삭제·정리됐거나 끝났다. */
  removed = false;
  /** core가 세션을 끝내려 해 탭을 닫으라고 했다(session.closeTab). 묻지 않고 닫는다. */
  closeOrdered = false;
  /** 웹뷰 없이 세션에만 붙어 있다(아직 보지 않은, 고정된 세션의 탭). 그 탭의 웹뷰가 서면 새 SessionTab이 이어받는다. */
  held = false;
  /** 이 화면이 세션에서 떨어졌다(탭을 닫음). */
  ended = false;
  /** 웹뷰가 알린 자기 창 크기(글자 크기 기본값 기준). PTY 크기가 아니다. */
  fit: Size | undefined;

  private view: TabView | null = null;
  // snapshot을 그렸는가. 그 전의 출력은 버린다 — 이어 그릴 바탕이 없다.
  private drawn = false;
  private lastSeq = 0;
  private creating = false;
  // 보낼 입력(받은 차례). 맨 앞 것만 나가 있고, 그 답을 받은 뒤 다음을 보낸다 — 다시 붙는 중에 앞 입력이 거절되고
  // 뒤 입력이 먼저 들어가 순서가 바뀌거나, core의 동시 요청 상한(busy)에 걸리지 않게. snapshot을 그리기 전에는 보내지 않는다.
  private outbox: string[] = [];
  private sending = false;
  // 그린 snapshot의 회차. 거절된 입력이 지금 화면에서 나간 것인지 가른다.
  private drawGen = 0;
  // 연결이 끝난 횟수. 요청을 보낸 뒤 연결이 끝났으면(core.closing 뒤 늦게 온 답 등) 그 답의 snapshot은 그리지 않는다 —
  // 그리면 닫아 둔 송신이 다시 열려 내려가는 core로 입력이 간다. 다시 붙은 뒤의 open이 그린다.
  private lostGen = 0;
  // session.open이 가 있다. 끊긴 채 입력이 들어오면 이것이 없을 때만 다시 열어 본다.
  private opening = false;
  // 다시 열기: 마지막 open만 그린다. 실패하면 간격을 늘려 가며 다시 연다.
  private openGen = 0;
  private openFailures = 0;
  private retryTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly hub: TabHub,
    init: { sessionId?: string; harness: Harness | null; title: string },
  ) {
    this.sessionId = init.sessionId;
    this.harness = init.harness;
    this.title = init.title;
  }

  restoreState(): RestoreState | null {
    return this.sessionId ? { sessionId: this.sessionId, harness: this.harness, title: this.title } : null;
  }

  /** 웹뷰가 섰다. 그 사이 세션이 지워졌으면 로딩 화면을 남기지 않고 닫는다. */
  attachView(view: TabView): void {
    this.view = view;
    if (this.hub.platform) view.post({ type: 'platform', platform: this.hub.platform });
    if (this.removed || this.closeOrdered) view.close();
  }

  /** 패널이 닫혔다. 다시 붙기 전까지 출력을 버리고, 다시 붙으면 open으로 snapshot부터 그린다. */
  detachView(): void {
    this.view = null;
    this.drawn = false;
    this.stopRetry();
  }

  setPlatform(platform: Platform): void {
    this.view?.post({ type: 'platform', platform });
  }

  private stopRetry(): void {
    if (this.retryTimer) clearTimeout(this.retryTimer);
    this.retryTimer = undefined;
  }

  /** 새 세션을 띄우고 이 탭을 붙인다. 크기는 웹뷰가 알린 창 크기다. */
  async create(workspacePath: string): Promise<void> {
    const fit = this.fit;
    const harness = this.harness;
    if (!fit || !harness || this.sessionId || this.creating) return;
    this.creating = true;
    const lostAt = this.lostGen;
    try {
      await this.hub.api.session.create(
        { workspacePath, kind: 'cli', harness, cols: fit.cols, rows: fit.rows },
        {
          onSnapshot: (r) => {
            this.sessionId = r.sessionId;
            // 답을 기다리는 사이 탭이 닫혔다. 붙은 화면이 이 탭뿐이므로 떨어지면 세션이 끝난다.
            if (this.ended) {
              this.hub.api.session.detach({ sessionId: r.sessionId }).catch(noop);
              return;
            }
            this.hub.add(this);
            this.view?.sessionAssigned?.(r.sessionId);
            this.running = true;
            const state = this.restoreState();
            if (state) this.view?.post({ type: 'state', state });
            if (lostAt !== this.lostGen) return;
            this.draw(r.snapshot, fit.cols, fit.rows);
          },
        },
      );
      // 띄우는 사이 창 크기가 바뀌었으면 마지막 크기를 알린다.
      if (this.fit && (this.fit.cols !== fit.cols || this.fit.rows !== fit.rows)) this.fitChanged(this.fit);
    } catch (e) {
      // 시한으로 실패했으면 core에서는 늦게 세션이 생겼을 수 있지만 이 탭은 그 세션을 알아볼 길이 없다.
      this.text(
        `\r\n${vscode.l10n.t('[Ergane] Couldn’t start the session: {0}', errorText(e))}\r\n${vscode.l10n.t('Close this tab and start a new session.')}\r\n`,
      );
    } finally {
      this.creating = false;
    }
  }

  /** 세션에 붙어 snapshot을 받는다. 끝난 세션이면 core가 이어 연다. resync·다시 붙기·되살리기가 같은 길이다. */
  //
  // 실패하면(시한 포함) 탭이 닫히거나 세션이 지워지기 전까지 간격을 늘려 가며 다시 연다. 출력은 성공한 snapshot부터
  // 다시 그린다. 연결이 끊겨 실패한 것은 다시 붙을 때 onConnected가 다시 연다.
  async open(): Promise<void> {
    this.stopRetry();
    const sessionId = this.sessionId;
    const fit = this.fit;
    if (!sessionId || !fit || this.ended || this.removed || !(this.view || this.held)) return;
    const gen = ++this.openGen;
    const lostAt = this.lostGen;
    this.drawn = false;
    this.opening = true;
    try {
      await this.hub.api.session.open(
        { sessionId, cols: fit.cols, rows: fit.rows },
        {
          onSnapshot: (r) => {
            // 기다리는 사이 탭을 닫았다. 닫을 때 보낸 detach보다 이 open이 core에서 늦게 처리됐을 수 있어 다시 뗀다.
            // 이 창에 같은 세션의 새 탭이 있으면 그 탭이 붙어 있는 것이므로 둔다.
            if (this.ended) {
              if (!this.hub.get(sessionId)) this.hub.api.session.detach({ sessionId }).catch(noop);
              return;
            }
            if (gen !== this.openGen || lostAt !== this.lostGen) return;
            this.openFailures = 0;
            this.running = r.running;
            this.draw(r.snapshot, r.cols, r.rows);
          },
        },
      );
    } catch (e) {
      if (gen !== this.openGen || this.ended) return;
      if (e instanceof CoreRequestError && e.kind === 'not-found') {
        this.removed = true;
        this.view?.close();
        return;
      }
      if (this.openFailures === 0) this.text(`\r\n${vscode.l10n.t('[Ergane] Couldn’t open the session: {0}. Retrying.', errorText(e).replace(/\.$/, ''))}\r\n`);
      this.openFailures += 1;
      if (e instanceof CoreRequestError && e.kind === 'disconnected') {
        this.hub.connected = false;
        return;
      }
      this.retryTimer = setTimeout(() => {
        this.retryTimer = undefined;
        // 끊긴 것을 알면 보내지 않는다 — 대기열에 쌓인 open이 다시 붙은 뒤 늦게 나간다. 다시 붙으면 onConnected가 연다.
        if (gen === this.openGen && this.hub.connected) void this.open();
      }, this.hub.retryDelay(this.openFailures));
    } finally {
      if (gen === this.openGen) this.opening = false;
    }
  }

  private draw(snapshot: Snapshot, cols: number, rows: number): void {
    if (!this.view) return;
    this.lastSeq = snapshot.seq;
    this.drawn = true;
    this.drawGen += 1;
    this.view.post({ type: 'snapshot', cols, rows, seq: snapshot.seq, data: snapshot.dataBase64 });
    this.pump();
  }

  private text(data: string): void {
    this.view?.post({ type: 'text', data });
  }

  onOutput(p: SessionOutputParams): void {
    // seq가 snapshot 이하인 출력은 snapshot에 이미 들어 있다(spec/03 7.3절).
    if (!this.drawn || !this.view || p.seq <= this.lastSeq) return;
    this.lastSeq = p.seq;
    this.view.post({ type: 'output', data: p.dataBase64 });
  }

  onSize(p: SessionSizeParams): void {
    this.view?.post({ type: 'size', cols: p.cols, rows: p.rows });
  }

  /** 세션이 끝났다. 묻지 않고 탭을 닫는다. 하니스가 스스로 0이 아닌 코드로 끝났으면 알린다(spec/02 2.2절). */
  onExit(p: SessionExitParams): void {
    if (p.spontaneous && p.code !== 0 && this.harness) {
      const args = { harness: this.harness, code: String(p.code) };
      const text = ['session.crashed', 'session.crashed-detail'].map((code) => sentence({ code, args })).join(' ');
      void vscode.window.showWarningMessage(text);
    }
    this.removed = true;
    // 패널이 닫혔다는 알림은 늦게 온다. 그 사이 다시 열린 세션이 새 탭을 얻게 먼저 놓는다.
    this.leave(false);
    this.view?.close();
  }

  onRemoved(): void {
    this.removed = true;
    if (this.held) this.leave(false);
    this.view?.close();
  }

  onCloseTab(): void {
    this.closeOrdered = true;
    if (this.held) this.leave();
    this.view?.close();
  }

  /** 연결이 끝났다(onDisconnected). 송신을 닫는다 — 그 뒤 입력은 다시 붙어 연 snapshot 뒤에 보낸다. */
  connectionLost(): void {
    this.drawn = false;
    this.lostGen += 1;
  }

  /** 세션 목록의 이 세션 줄로 이름·작업 폴더를 맞춘다. */
  applyListItem(item: SessionListItem): void {
    this.cwd = item.cwd;
    this.pinned = !!item.pinnedAt;
    if (item.model) this.harness = item.model;
    const title = sessionLabel(item);
    if (title === this.title) return;
    this.title = title;
    this.view?.setTitle(title);
    const state = this.restoreState();
    if (state) this.view?.post({ type: 'state', state });
  }

  fitChanged(size: Size): void {
    this.fit = size;
    if (this.sessionId && !this.ended) this.hub.api.session.resize({ sessionId: this.sessionId, ...size }).catch(noop);
  }

  input(data: string): void {
    if (this.ended) return;
    this.outbox.push(data);
    // snapshot을 그린 화면이 아니면 입력은 쌓이기만 한다. 다시 붙기가 실패해 서 있으면 아무 요청도 가지 않아 core 연결이
    // 다시 시도되지 않으므로, 입력이 session.open을 보내 깨운다. 그 snapshot 뒤에 쌓인 입력이 나간다.
    if (!this.drawn && !this.opening && !this.creating && this.sessionId && this.view) void this.open();
    this.pump();
  }

  // 맨 앞 입력을 보낸다. 답에 따라:
  //   - 받음: 빼고 다음으로.
  //   - core가 거절했고 그 뒤 탭을 다시 열었거나 다시 여는 중(다시 붙자마자 PTY가 서기 전에 나간 것): 맨 앞에 둔 채
  //     지금 snapshot 뒤에(아직이면 다음 snapshot 뒤에) 다시 보낸다.
  //   - 지금 그린 화면에서 core가 거절함(프로세스가 끝남 등): 버리고 다음으로.
  //   - core가 내려가는 중(closing): 받지 않았으므로 맨 앞에 둔 채 송신을 닫는다.
  //   - 끊긴 연결·시한: 들어갔는지 알 수 없어 다시 보내지 않는다. 끊김이면 송신을 닫는다 — 다시 붙으면 onConnected가
  //     탭을 다시 열고 그 snapshot 뒤에 남은 입력을 보낸다. 연결이 끝났다는 알림(onDisconnected)도 송신을 닫는다.
  private pump(): void {
    const sessionId = this.sessionId;
    if (this.sending || !sessionId || !this.drawn || this.ended || this.outbox.length === 0) return;
    const data = this.outbox[0];
    const gen = this.drawGen;
    this.sending = true;
    this.hub.api.session
      .input({ sessionId, dataBase64: Buffer.from(data, 'utf8').toString('base64') })
      .then(
        () => {
          this.outbox.shift();
        },
        (e: unknown) => {
          // core가 내려가는 중이라 받지 않았다: 맨 앞에 둔 채 송신을 닫는다(다시 붙어 연 snapshot 뒤에 보낸다).
          if (e instanceof CoreRequestError && e.kind === 'closing') {
            this.drawn = false;
            this.hub.connected = false;
            return;
          }
          const rejected = e instanceof CoreRequestError && !CLIENT_ERROR_KINDS.has(e.kind);
          if (rejected && !(this.drawn && gen === this.drawGen)) return;
          this.outbox.shift();
          if (e instanceof CoreRequestError && e.kind === 'disconnected') {
            this.drawn = false;
            this.hub.connected = false;
          }
        },
      )
      .finally(() => {
        this.sending = false;
        this.pump();
      });
  }

  /**
   * 끌어 놓은 파일(조각 하나)을 core에 저장하고 저장한 절대 경로를 돌려준다(spec/03 13.1절). 웹뷰가 파일을 조각으로 나눠 같은
   * `upload.id`로 차례로 보낸다(5.4절 첨부).
   */
  async saveAttachment(name: string, dataBase64: string, upload?: AttachmentUpload): Promise<string> {
    const workspaceId = this.hub.api.workspace()?.workspaceId;
    if (!workspaceId) throw new Error('워크스페이스가 없다');
    const sessionId = this.sessionId;
    if (!sessionId) throw new Error('세션이 아직 시작되지 않았다');
    return (await this.hub.api.attachment.save({ workspaceId, sessionId, name, dataBase64, ...(upload ? { upload } : {}) })).path;
  }

  /** 이 탭에 초점이 왔다. 이 화면이 크기 주인이 되고 core가 열람 시각을 남긴다(spec/03 7.3·7.5절). */
  focus(): void {
    if (!this.sessionId || !this.fit || this.ended) return;
    this.hub.api.session.focus({ sessionId: this.sessionId, ...this.fit }).catch(noop);
  }

  sendPrompt(text: string): boolean {
    if (!this.sessionId || !this.running || this.ended || !text) return false;
    this.hub.api.session.sendPrompt({ sessionId: this.sessionId, text }).catch(noop);
    return true;
  }

  /**
   * 패널이 닫혔을 때(spec/02 2.2절). 'kept'면 사용자가 취소했거나 고정된 세션이다 — 화면은 탭을 다시 열고 open으로 다시 붙인다.
   * 확인 창은 core가 '진행 중'이라 하고 다른 화면이 없을 때만 띄운다. 판정할 수 없으면 묻지 않는다.
   */
  async requestClose(ctx: CloseContext): Promise<'closed' | 'kept'> {
    this.detachView();
    if (this.ended) return 'closed';
    const sessionId = this.sessionId;
    if (!sessionId) {
      // create 답 전. 답이 오면 그 자리에서 뗀다.
      this.ended = true;
      return 'closed';
    }
    // core가 끝내는 중이다. 묻지 않고 평소처럼 뗀다 — 끝내기가 실패해도 아무도 보지 않는 세션으로 남지 않게.
    if (this.closeOrdered && !this.removed) {
      this.leave(!ctx.shuttingDown);
      return 'closed';
    }
    if (this.pinned && !this.removed && !ctx.shuttingDown) return 'kept';
    const state = {
      shuttingDown: ctx.shuttingDown,
      removed: this.removed,
      running: this.running,
      askDisabled: ctx.askDisabled,
    };
    const plan = closeNeedsPlan(state) ? await this.hub.api.session.closePlan({ sessionId }).catch(() => null) : null;
    if (decideClose(state, plan) === 'ask' && !(await ctx.ask(this.title)) && !this.removed) return 'kept';
    // 창이 내려가는 중이면 연결이 끊기며 core가 뗀다. 지워진 세션은 뗄 것이 없다.
    this.leave(!ctx.shuttingDown && !this.removed);
    return 'closed';
  }

  /** 이 화면을 세션에서 뗀다. */
  leave(detach = true): void {
    if (this.ended) return;
    this.ended = true;
    this.stopRetry();
    this.outbox = [];
    this.hub.remove(this);
    if (detach && this.sessionId) this.hub.api.session.detach({ sessionId: this.sessionId }).catch(noop);
  }
}

// ─── 열린 탭 묶음과 core 이벤트 ───

export interface HubHandlers {
  /** session.reveal: 이 화면에서 그 세션을 열고 앞으로. */
  reveal(sessionId: string): void;
  /** session.openTab: 탭으로 열되 초점은 옮기지 않는다. */
  openTab(sessionId: string): void;
  /** 이 창 워크스페이스의 세션 목록을 새로 받았다. */
  listed(items: SessionListItem[]): void;
}

export class TabHub {
  private readonly tabs = new Map<string, SessionTab>();
  private listing: Promise<void> | null = null;
  private listAgain = false;
  /** 다시 열기 간격(실패 횟수별). 시험이 바꾼다. */
  retryDelay: (attempt: number) => number = openRetryDelay;
  /** 연결이 붙어 있다고 보는가. 연결이 끝나거나(onDisconnected) 요청이 끊김·closing으로 실패하면 거짓, 붙으면 참. 다시 열기 재시도는 참일 때만 보낸다. */
  connected = true;
  platform: Platform | undefined;

  constructor(readonly api: CoreApi) {}

  add(tab: SessionTab): void {
    if (!tab.sessionId) return;
    const old = this.tabs.get(tab.sessionId);
    if (old?.held) old.leave(false);
    this.tabs.set(tab.sessionId, tab);
  }

  /** 웹뷰 없이 세션에 붙어 둔다. 같은 세션의 탭이 add되면 떼지 않고 넘겨준다. */
  hold(item: SessionListItem): void {
    if (this.tabs.has(item.sessionId)) return;
    const tab = new SessionTab(this, { sessionId: item.sessionId, harness: item.model ?? null, title: sessionLabel(item) });
    tab.held = true;
    tab.fit = HELD_SIZE;
    this.add(tab);
    void tab.open();
  }

  remove(tab: SessionTab): void {
    if (tab.sessionId && this.tabs.get(tab.sessionId) === tab) this.tabs.delete(tab.sessionId);
  }

  get(sessionId: string): SessionTab | undefined {
    return this.tabs.get(sessionId);
  }

  all(): SessionTab[] {
    return [...this.tabs.values()];
  }

  /** core 이벤트를 탭에 잇는다. 구독은 다시 붙어도 이어진다. */
  wire(h: HubHandlers): Disposable[] {
    const { api } = this;
    return [
      api.on('session.output', (p) => this.tabs.get(p.sessionId)?.onOutput(p)),
      api.on('session.size', (p) => this.tabs.get(p.sessionId)?.onSize(p)),
      api.on('session.resync', (p) => void this.tabs.get(p.sessionId)?.open()),
      api.on('session.exit', (p) => this.tabs.get(p.sessionId)?.onExit(p)),
      api.on('session.removed', (p) => this.tabs.get(p.sessionId)?.onRemoved()),
      api.on('session.closeTab', (p) => this.tabs.get(p.sessionId)?.onCloseTab()),
      api.on('session.reveal', (p) => h.reveal(p.sessionId)),
      api.on('session.openTab', (p) => h.openTab(p.sessionId)),
      // 다른 화면이 이 폴더의 프로젝트를 지운다(spec/02 6.1절). 세션 탭만 닫고 폴더는 열어 둔다. 이 창에는 저장할 것이 없다.
      api.on('workspace.release', (p) => {
        if (p.phase === 'close' && p.workspaceId === api.workspace()?.workspaceId) for (const tab of this.all()) tab.onCloseTab();
        void api.released({ requestId: p.requestId, unsaved: [] }).catch(() => undefined);
      }),
      api.on('sessions.changed', (p) => {
        if (p.workspaceId === api.workspace()?.workspaceId) void this.refresh(h);
      }),
      api.onDisconnected(() => {
        this.connected = false;
        for (const tab of this.all()) tab.connectionLost();
      }),
      api.onConnected((info) => {
        this.connected = true;
        this.platform = info.platform;
        if (info.platform) for (const tab of this.all()) tab.setPlatform(info.platform);
        // 다시 붙었으면 열린 탭을 다시 연다 — 끊긴 사이의 출력은 snapshot에 담겨 온다(spec/03 2.3절).
        if (info.reconnect) for (const tab of this.all()) void tab.open();
        void this.refresh(h);
      }),
    ];
  }

  /** 세션 목록을 다시 받아 탭 이름을 맞추고 h.listed에 넘긴다. 받는 중에 또 부르면 끝난 뒤 한 번 더 받는다. */
  refresh(h: Pick<HubHandlers, 'listed'>): Promise<void> {
    if (this.listing) {
      this.listAgain = true;
      return this.listing;
    }
    this.listing = (async () => {
      do {
        this.listAgain = false;
        const workspaceId = this.api.workspace()?.workspaceId;
        if (!workspaceId) return;
        let items: SessionListItem[];
        try {
          items = await this.api.session.list({ workspaceId });
        } catch (e) {
          output.warn(`세션 목록을 받지 못했다: ${errorText(e)}`);
          return;
        }
        for (const item of items) this.tabs.get(item.sessionId)?.applyListItem(item);
        h.listed(items);
      } while (this.listAgain);
    })().finally(() => {
      this.listing = null;
    });
    return this.listing;
  }
}

// ─── VS Code 패널 ───

// 익스텐션이 내려가는 중인가. 그때는 패널이 통째로 사라지는 중이라 닫기 확인을 띄우지 않는다.
let shuttingDown = false;
export function markShuttingDown(): void {
  shuttingDown = true;
}

// 그룹 포커스 명령. n번째 그룹에 포커스를 준 뒤 그 옆에 빈 그룹을 끼운다(spec/02 2.8절).
const FOCUS_GROUP = [
  'workbench.action.focusFirstEditorGroup',
  'workbench.action.focusSecondEditorGroup',
  'workbench.action.focusThirdEditorGroup',
  'workbench.action.focusFourthEditorGroup',
  'workbench.action.focusFifthEditorGroup',
  'workbench.action.focusSixthEditorGroup',
  'workbench.action.focusSeventhEditorGroup',
  'workbench.action.focusEighthEditorGroup',
];

// 세션 탭이 활성화될 때 emit. 사이드바가 받아 목록 선택을 맞춘다.
export const chatPanelEvents = new vscode.EventEmitter<{ sessionId: string }>();

interface PanelEnv {
  hub: TabHub;
  /** 에셋 루트(out/vendor, media). */
  assets: vscode.Uri;
}
let env: PanelEnv | undefined;

const panels = new Set<ChatPanel>();

/** 그 세션의 열린 탭. */
function getActivePanel(sessionId: string): ChatPanel | undefined {
  return [...panels].find((p) => p.sessionId === sessionId && !p.tab.ended);
}

interface OpenOptions {
  harness: Harness | null;
  title: string;
  /** 서브·`session new` 탭(session.openTab)은 커서를 뺏지 않는다. */
  preserveFocus: boolean;
  sessionId?: string;
  /** 새 세션이면 그 폴더에서 session.create. */
  createIn?: string;
}

/** 웹뷰가 가려진 채 뜰 때 기본 터미널 크기. 같은 칸에 잰 탭이 있으면 그 크기를 먼저 쓴다. */
const DEFAULT_FIT: Size = { cols: 120, rows: 30 };

/** 이 익스텐션이 되살리는 세션 탭의 웹뷰 종류. */
const CHAT_VIEW = 'ergane.chat';
/** 옛 이름(AgentBridge)의 세션 탭. 옛 익스텐션이 없을 때만 이어받는다. */
const OLD_CHAT_VIEW = 'agentbridge.chat';
let chatViews = [CHAT_VIEW];

function isChatTab(tab: vscode.Tab): boolean {
  const { input } = tab;
  // 탭의 종류 앞에는 VS Code가 붙인 말이 있다(`mainThreadWebview-ergane.chat`).
  return input instanceof vscode.TabInputWebview && chatViews.some((v) => input.viewType === v || input.viewType.endsWith(`-${v}`));
}

function fileTabUri(tab: vscode.Tab): vscode.Uri | undefined {
  const { input } = tab;
  if (
    input instanceof vscode.TabInputText ||
    input instanceof vscode.TabInputCustom ||
    input instanceof vscode.TabInputNotebook
  ) {
    return input.uri;
  }
  if (input instanceof vscode.TabInputTextDiff || input instanceof vscode.TabInputNotebookDiff) {
    return input.modified;
  }
  return undefined;
}

export class ChatPanel implements TabView {
  private panel: vscode.WebviewPanel;
  // 탭이 지금 열려 있는가. 닫기 확인을 기다리는 동안은 닫혀 있다 — 그 사이 패널을 건드리면 안 된다.
  private panelOpen = true;
  // 닫히기 직전 자리. 닫기를 취소하면 여기로 되살린다(spec/02 2.2절).
  private place: Place | undefined;
  // 마지막으로 알려진 칸 번호. 패널이 닫힌 뒤 잠금 해제 판정에 쓴다.
  private lastColumn: number | undefined;
  // 기존 탭 뒤로 열려 아직 앞으로 나온 적이 없는가.
  private openedBehind: boolean;
  // 웹뷰가 키보드 포커스를 쥐고 있는가. 새 칸을 만들거나 뒤로 열 때 포커스를 돌려줄 탭을 고른다.
  private webviewFocused = false;
  // 키보드 포커스를 가지고 열었는가. 있던 칸에 합류하면 웹뷰가 서기 전에 준 포커스가 사라져, 선 뒤에 한 번 다시 준다.
  private focusOnReady = false;
  private disposed = false;

  private constructor(
    panel: vscode.WebviewPanel,
    readonly tab: SessionTab,
    private readonly createIn: string | undefined,
    openedBehind: boolean,
  ) {
    this.panel = panel;
    this.lastColumn = panel.viewColumn;
    this.openedBehind = openedBehind;
    if (!openedBehind) this.markFront();
    panels.add(this);
    this.wirePanel();
    ChatPanel.track(this);
    // 패널을 놓는 사이 세션이 지워졌다(복원·다시 열기 포함). 로딩 화면을 남기지 않는다.
    if (tab.removed) this.close();
  }

  static async open(opts: OpenOptions): Promise<ChatPanel | undefined> {
    if (!env) return undefined;
    const { hub, assets } = env;
    return ChatPanel.enqueuePlace(async () => {
      const tab = new SessionTab(hub, { sessionId: opts.sessionId, harness: opts.harness, title: opts.title });
      hub.add(tab);
      const placed = await ChatPanel.placeWebview(assets, opts.title, opts.preserveFocus);
      // 뒤로 열린 탭은 웹뷰가 크기를 재지 못한다. 같은 칸의 탭이 잰 크기를 먼저 쓴다.
      if (placed.openedBehind) tab.fit = ChatPanel.fitInColumn(placed.column);
      const chat = new ChatPanel(placed.panel, tab, opts.createIn, placed.openedBehind);
      chat.focusOnReady = !opts.preserveFocus;
      return chat;
    });
  }

  // 창을 다시 열 때 VS Code가 되살린 패널. 그룹 잠금은 VS Code가 레이아웃으로 되돌리므로 손대지 않는다.
  static revive(panel: vscode.WebviewPanel, state: RestoreState): ChatPanel | undefined {
    if (!env) return undefined;
    const tab = new SessionTab(env.hub, state);
    env.hub.add(tab);
    return new ChatPanel(panel, tab, undefined, !panel.visible);
  }

  // ─── 칸 고르기와 잠금·해제(spec/02 2.8절) ───
  //
  // 메인·서브를 가리지 않고 Ergane 탭이 있는 칸에 모으며, 없으면 빈 칸 하나를 쓰거나 오른쪽(설정이 down이면 아래)에
  // 새 칸을 만들어 잠근다. 여러 탭이 한꺼번에 열려도 하나씩 차례로 자리를 잡는다.
  private static placeQueue: Promise<unknown> = Promise.resolve();
  private static reassertedFront: { column: number; chat: ChatPanel } | undefined;

  private static enqueuePlace<T>(fn: () => Promise<T>): Promise<T> {
    const run = ChatPanel.placeQueue.then(fn);
    ChatPanel.placeQueue = run.then(noop, noop);
    return run;
  }

  private static sideDirection(): 'right' | 'down' {
    const dir = vscode.workspace.getConfiguration('workbench.editor').get<string>('openSideBySideDirection');
    return dir === 'down' ? 'down' : 'right';
  }

  private static async lockActiveGroup(): Promise<void> {
    try {
      await vscode.commands.executeCommand('workbench.action.lockEditorGroup');
    } catch (err) {
      output.warn(`에디터 그룹 잠금 실패 (무시하고 계속): ${String(err)}`);
    }
  }

  private static async placeWebview(
    assets: vscode.Uri,
    title: string,
    preserveFocus: boolean,
  ): Promise<{ panel: vscode.WebviewPanel; column: number; openedBehind: boolean }> {
    let pick = pickGroup(ChatPanel.snapshotForPick(), ChatPanel.sideDirection());
    const focused = preserveFocus ? ChatPanel.focusedChat() : undefined;
    const prevActiveColumn = vscode.window.tabGroups.activeTabGroup?.viewColumn;

    if (pick.kind === 'new') {
      try {
        await vscode.commands.executeCommand(
          pick.direction === 'down' ? 'workbench.action.newGroupBelow' : 'workbench.action.newGroupRight',
        );
      } catch (err) {
        // 새 칸을 만들지 못하면 초점 칸에 열고 잠그지 않는다(spec/02 2.8절).
        output.warn(`칸 만들기 실패, 초점 칸에 연다: ${String(err)}`);
        pick = { kind: 'join', column: prevActiveColumn ?? 1, lock: false };
      }
    }

    if (pick.kind === 'new') {
      const column = vscode.window.tabGroups.activeTabGroup?.viewColumn ?? (prevActiveColumn ?? 1) + 1;
      const panel = ChatPanel.createPanel(assets, title, column, preserveFocus);
      // 새 칸이 활성인 지금 잠가야 서브 탭(preserveFocus)에서도 보던 칸이 아니라 새 칸에만 잠금이 걸린다.
      await ChatPanel.lockActiveGroup();
      if (preserveFocus) {
        if (focused) {
          focused.panel.reveal(undefined, false);
          focused.webviewFocused = true;
        } else if (prevActiveColumn !== undefined && prevActiveColumn <= FOCUS_GROUP.length) {
          try {
            await vscode.commands.executeCommand(FOCUS_GROUP[prevActiveColumn - 1]);
          } catch (err) {
            output.warn(`포커스 되돌리기 실패: ${String(err)}`);
          }
        }
      }
      return { panel, column, openedBehind: false };
    }

    const { column, lock } = pick;
    const prevTab = preserveFocus
      ? vscode.window.tabGroups.all.find((g) => g.viewColumn === column)?.activeTab
      : undefined;
    const prevChat = preserveFocus ? ChatPanel.visibleChatIn(column) : undefined;
    const panel = ChatPanel.createPanel(assets, title, column, preserveFocus);
    // 빈 칸 하나뿐인 편집 영역에서 시작했다 — 유일한 활성 칸이므로 탭을 연 뒤 한 번 잠근다.
    if (lock) await ChatPanel.lockActiveGroup();
    // createWebviewPanel은 preserveFocus여도 새 탭을 그 칸의 앞으로 내보낸다. 보던 탭을 다시 앞으로 돌린다.
    let openedBehind = false;
    if (prevChat) {
      const keepWebviewFocus = prevChat === focused;
      prevChat.panel.reveal(undefined, !keepWebviewFocus);
      if (keepWebviewFocus) prevChat.webviewFocused = true;
      prevChat.markFront();
      openedBehind = true;
    } else if (prevTab) {
      openedBehind = await ChatPanel.showFileTab(prevTab, column);
    }
    return { panel, column, openedBehind };
  }

  // 파일 탭을 그 칸의 앞으로 다시 연다. 파일이 아닌 탭(설정, 다른 익스텐션의 화면 등)은 API로 다시 열 수 없다.
  private static async showFileTab(tab: vscode.Tab, column: number): Promise<boolean> {
    const { input } = tab;
    const options = { viewColumn: column, preserveFocus: true, preview: tab.isPreview };
    try {
      if (input instanceof vscode.TabInputText) {
        await vscode.window.showTextDocument(input.uri, options);
      } else if (input instanceof vscode.TabInputTextDiff) {
        await vscode.commands.executeCommand('vscode.diff', input.original, input.modified, tab.label, options);
      } else if (input instanceof vscode.TabInputCustom) {
        await vscode.commands.executeCommand('vscode.openWith', input.uri, input.viewType, options);
      } else if (input instanceof vscode.TabInputNotebook) {
        await vscode.commands.executeCommand('vscode.openWith', input.uri, input.notebookType, options);
      } else {
        return false;
      }
      return true;
    } catch (err) {
      output.warn(`보던 탭 되돌리기 실패: ${String(err)}`);
      return false;
    }
  }

  private static createPanel(
    assets: vscode.Uri,
    title: string,
    viewColumn: number,
    preserveFocus: boolean,
  ): vscode.WebviewPanel {
    return vscode.window.createWebviewPanel(
      CHAT_VIEW,
      tabTitle(title),
      { viewColumn, preserveFocus },
      { enableScripts: true, retainContextWhenHidden: true, localResourceRoots: ChatPanel.localRoots(assets) },
    );
  }

  private static visibleChatIn(column: number): ChatPanel | undefined {
    const group = vscode.window.tabGroups?.all?.find((g) => g.viewColumn === column);
    if (group?.activeTab && !isChatTab(group.activeTab)) return undefined;
    const front = ChatPanel.reassertedFront;
    if (
      front &&
      front.column === column &&
      front.chat.panelOpen &&
      !front.chat.disposed &&
      (front.chat.panel.viewColumn ?? front.chat.lastColumn) === column
    ) {
      return front.chat;
    }
    return [...ChatPanel.tracked].find(
      (c) =>
        c.panelOpen &&
        !c.disposed &&
        !c.openedBehind &&
        (c.panel.viewColumn ?? c.lastColumn) === column &&
        c.panel.visible,
    );
  }

  private markFront(): void {
    if (this.lastColumn !== undefined) ChatPanel.reassertedFront = { column: this.lastColumn, chat: this };
  }

  private static fitInColumn(column: number): Size | undefined {
    for (const c of ChatPanel.tracked) {
      if (!c.panelOpen || c.disposed || !c.tab.fit) continue;
      if ((c.panel.viewColumn ?? c.lastColumn) === column) return { ...c.tab.fit };
    }
    return undefined;
  }

  // 지금 키보드를 쥔 세션 탭. 웹뷰가 알린 focus·blur로 안다 — 확장 API로는 포커스 위치를 못 읽는다.
  private static focusedChat(): ChatPanel | undefined {
    return [...ChatPanel.tracked].find((c) => c.webviewFocused && c.panelOpen && !c.disposed);
  }

  // Ergane 탭이 닫힌 뒤 그 칸의 잠금을 풀지 본다(spec/02 2.8절). 고정 탭을 되살리기 전에는 풀지 않는다.
  static onChatTabsClosed(closedChats: readonly vscode.Tab[], hub: TabHub): void {
    const heldLabels = new Set(hub.all().filter((t) => t.held).map((t) => tabTitle(t.title)));
    for (const t of closedChats) {
      if (!heldLabels.has(t.label)) ChatPanel.checkUnlockLater(t.group?.viewColumn);
    }
  }

  // 닫힘 알림(tabGroups)과 onDidDispose는 어느 쪽이 먼저 올지 정해져 있지 않다(Antigravity IDE는 닫힘 알림이 먼저다).
  // 둘 다에서 부르고, 그 칸에 아직 닫기로 확정되지 않은 탭(onDidDispose 전, 확인 창 대기)이 있으면 풀지 않는다.
  private static checkUnlockLater(column: number | undefined): void {
    setTimeout(() => {
      if (shuttingDown) return;
      // 닫힌 패널의 viewColumn은 읽으면 예외가 난다. 확인 창을 기다리는 탭은 마지막 칸 번호를 쓴다.
      if ([...ChatPanel.tracked].some((c) => (c.panelOpen ? c.panel.viewColumn : c.lastColumn) === column)) return;
      void ChatPanel.maybeUnlockGroup(column);
    }, 0);
  }

  private static async maybeUnlockGroup(closedColumn: number | undefined): Promise<void> {
    const plan = planUnlock(ChatPanel.snapshotGroups(), closedColumn);
    if (plan.kind === 'none') return;
    try {
      if (plan.kind === 'unlock-active') {
        await vscode.commands.executeCommand('workbench.action.unlockEditorGroup');
      } else {
        await vscode.commands.executeCommand('workbench.action.unlockEditorGroup', plan.uri);
      }
    } catch (err) {
      output.warn(`에디터 그룹 잠금 해제 실패: ${String(err)}`);
    }
  }

  // 옛 이름의 탭 가운데 이어받지 못한 것을 닫는다(spec/03 12.3절). 옛 익스텐션을 지웠으면 VS Code가 창을 켤 때 보이는 탭을
  // '익스텐션 없음' 화면으로 먼저 채워 serializer를 부르지 않는다. `shown`은 켜질 때 보이던 탭이다. 뒤에 있던 탭은 앞으로 나올 때
  // 이어받으므로 두어야 한다.
  static async closeDeadOldTabs(shown: readonly vscode.Tab[]): Promise<void> {
    const dead = vscode.window.tabGroups.all.flatMap((g) =>
      g.tabs.filter(
        (t) =>
          shown.includes(t) &&
          ![...ChatPanel.tracked].some((c) => c.panelOpen && c.panel.viewColumn === g.viewColumn && c.panel.title === t.label),
      ),
    );
    if (dead.length > 0) await vscode.window.tabGroups.close(dead, true);
  }

  // 웹뷰가 읽는 로컬 리소스 — xterm 에셋(out/vendor)과 브랜드 에셋(media).
  private static localRoots(assets: vscode.Uri): vscode.Uri[] {
    return [
      vscode.Uri.joinPath(assets, 'out', 'vendor', '@xterm', 'xterm', 'css'),
      vscode.Uri.joinPath(assets, 'out', 'vendor', '@xterm', 'xterm', 'lib'),
      vscode.Uri.joinPath(assets, 'out', 'vendor', '@xterm', 'addon-fit', 'lib'),
      vscode.Uri.joinPath(assets, 'out', 'vendor', '@xterm', 'addon-webgl', 'lib'),
      vscode.Uri.joinPath(assets, 'out', 'vendor', '@xterm', 'addon-unicode11', 'lib'),
      vscode.Uri.joinPath(assets, 'out', 'terminal'),
      vscode.Uri.joinPath(assets, 'media'),
    ];
  }

  // ─── 닫히기 직전 자리 기록(spec/02 2.2절) ───
  //
  // 닫힌 뒤에는 자리가 이미 사라져 있으므로 미리 들고 있어야 한다. 탭·그룹이 바뀔 때 읽고, 넓이만
  // 바꾸는 조작은 이벤트가 없어 1초마다 다시 읽는다. 레이아웃은 창 하나에 하나라 패널마다 따로 돌지
  // 않고 열린 세션 패널 전부를 한 번에 갱신한다.
  private static readonly tracked = new Set<ChatPanel>();
  private static trackTimer: ReturnType<typeof setInterval> | undefined;
  private static trackSubs: vscode.Disposable[] = [];

  private static track(chat: ChatPanel): void {
    ChatPanel.tracked.add(chat);
    if (ChatPanel.trackTimer) return;
    const record = () => void ChatPanel.recordPlaces();
    ChatPanel.trackTimer = setInterval(record, 1000);
    ChatPanel.trackSubs = [
      vscode.window.tabGroups.onDidChangeTabs(record),
      vscode.window.tabGroups.onDidChangeTabGroups(record),
    ];
    record();
  }

  private static untrack(chat: ChatPanel): void {
    ChatPanel.tracked.delete(chat);
    if (ChatPanel.reassertedFront?.chat === chat) ChatPanel.reassertedFront = undefined;
    if (ChatPanel.tracked.size > 0 || !ChatPanel.trackTimer) return;
    clearInterval(ChatPanel.trackTimer);
    ChatPanel.trackTimer = undefined;
    for (const d of ChatPanel.trackSubs) d.dispose();
    ChatPanel.trackSubs = [];
  }

  private static snapshotGroups(): GroupSnapshot<vscode.Uri>[] {
    const activeGroup = vscode.window.tabGroups.activeTabGroup;
    return vscode.window.tabGroups.all.map((g) => ({
      column: g.viewColumn,
      active: g.isActive || g === activeGroup,
      tabs: g.tabs.map((t) => ({
        label: t.label,
        chat: isChatTab(t),
        active: t.isActive || g.activeTab === t,
        fileUri: fileTabUri(t),
      })),
    }));
  }

  // 연달아 열릴 때 앞 탭의 createWebviewPanel이 tabGroups.all에 아직 반영되지 않았더라도 그 칸에 Ergane 탭이 있음을 반영한다.
  private static snapshotForPick(): GroupSnapshot<vscode.Uri>[] {
    const groups = ChatPanel.snapshotGroups().map((g) => ({ ...g, tabs: [...g.tabs] }));
    for (const c of ChatPanel.tracked) {
      if (!c.panelOpen || c.disposed) continue;
      const col = c.panel.viewColumn ?? c.lastColumn;
      if (col === undefined) continue;
      let group = groups.find((g) => g.column === col);
      if (!group) {
        group = { column: col, active: false, tabs: [] };
        groups.push(group);
      }
      if (!group.tabs.some((t) => t.chat)) {
        group.tabs.push({ label: c.panel.title, chat: true });
      }
    }
    return groups;
  }

  // 레이아웃을 읽는 사이 탭이 닫히거나 옮겨질 수 있다. 앞뒤 자리가 같을 때만 남긴다 — 탭을 옮기면
  // 닫힘과 열림이 따로 오므로 닫힘만 보고 기록을 멈추면 옛 자리로 되살린다.
  private static async recordPlaces(): Promise<void> {
    const open = [...ChatPanel.tracked].filter((c) => c.panelOpen);
    if (open.length === 0) return;
    const before = ChatPanel.snapshotGroups();
    let layout: unknown;
    try {
      layout = await vscode.commands.executeCommand('vscode.getEditorLayout');
    } catch {
      return;
    }
    const after = ChatPanel.snapshotGroups();
    for (const chat of open) {
      if (!chat.panelOpen) continue;
      const a = locate(before, chat.panel.title);
      const b = locate(after, chat.panel.title);
      if (a && sameSpot(a, b)) {
        chat.place = { ...a, layout, groupCount: after.length };
        chat.lastColumn = a.column;
      }
    }
  }

  // 패널 하나에 붙는 배선 전부. 처음 열 때와 닫기 취소 뒤 다시 열 때가 같은 것을 쓴다 — 둘이 갈리면
  // 다시 연 탭에서만 입력이나 크기 알림이 안 먹는 상태가 생긴다.
  private wirePanel(): void {
    const assets = env!.assets;
    this.panel.webview.options = { enableScripts: true, localResourceRoots: ChatPanel.localRoots(assets) };
    const logo = vscode.Uri.joinPath(assets, 'media', 'logos', `${this.tab.harness ?? 'claude'}.svg`);
    this.panel.iconPath = { light: logo, dark: logo };
    this.panel.webview.html = this.buildHtml();

    this.panel.webview.onDidReceiveMessage((msg) => {
      switch (msg.type) {
        case 'ready':
          // 웹뷰가 섰다. 가려진 탭(measured=false)은 0 크기로 덮어쓰지 않고 기존·기본 크기를 쓴다.
          if (msg.measured !== false && msg.cols > 0 && msg.rows > 0) {
            this.tab.fit = { cols: msg.cols, rows: msg.rows };
          } else {
            this.tab.fit ??= DEFAULT_FIT;
          }
          this.tab.attachView(this);
          if (this.focusOnReady && this.panel.active) this.panel.reveal(undefined, false);
          this.focusOnReady = false;
          void (this.createIn && !this.tab.sessionId ? this.tab.create(this.createIn) : this.tab.open()).then(() => {
            if (this.panelOpen && this.panel.active) this.tab.focus();
          });
          break;
        case 'fit':
          if (msg.cols > 0 && msg.rows > 0) this.tab.fitChanged({ cols: msg.cols, rows: msg.rows });
          break;
        case 'redraw':
          void this.tab.open();
          break;
        case 'focus':
          this.webviewFocused = !!msg.focused;
          if (this.webviewFocused) this.tab.focus();
          break;
        case 'log':
          output.log(`[webview] ${msg.data}`);
          break;
        case 'attachSave':
          void this.handleAttachSave(msg.reqId, msg.name, msg.base64, msg.upload);
          break;
        case 'input':
          this.tab.input(msg.data);
          break;
        case 'dropPaths':
          // 끌어 놓은 경로(절대)를 세션 입력에 넣는다. 그림은 opencode·hermes·codex가 붙여넣기로 받고, 그 밖은 `@경로`다(데스크톱과 같은 insertion).
          this.tab.input((msg.paths as string[]).map((p) => insertion(p, this.tab.cwd, this.tab.harness)).join(''));
          break;
        case 'getSessions':
          void this.handleGetSessions();
          break;
        case 'openSession':
          void this.runSessionCommand('ergane.openSession', msg.workspaceId, msg.sessionId);
          break;
        case 'renameSession':
          void this.runSessionCommand('ergane.renameSession', msg.workspaceId, msg.sessionId);
          break;
        case 'deleteSession':
          void this.runSessionCommand('ergane.deleteSession', msg.workspaceId, msg.sessionId);
          break;
        case 'newSessionWithModel':
          void vscode.commands.executeCommand('ergane.newSessionWithModel', msg.model);
          break;
      }
    });

    this.panel.onDidDispose(() => {
      this.panelOpen = false;
      void this.onPanelClosed();
    });

    this.panel.onDidChangeViewState((e) => {
      if (e.webviewPanel.viewColumn !== undefined) this.lastColumn = e.webviewPanel.viewColumn;
      if (e.webviewPanel.active) {
        this.openedBehind = false;
        this.markFront();
        this.tab.focus();
        if (this.tab.sessionId) chatPanelEvents.fire({ sessionId: this.tab.sessionId });
      }
    });

    // 활성인 채로 생긴 패널 — onDidChangeViewState는 변화만 알리므로 처음 상태는 직접 넘긴다.
    if (this.tab.sessionId && this.panel.active) {
      const sessionId = this.tab.sessionId;
      setTimeout(() => {
        if (!this.disposed) chatPanelEvents.fire({ sessionId });
      }, 50);
    }
    // 뒤로 열린 탭은 사용자가 고르기 전까지 웹뷰가 서지 않을 수 있다. core의 30초 붙기 시한 안에 정상 크기로 먼저 붙어 둔다.
    if (!this.createIn && this.tab.sessionId && (this.openedBehind || !this.panel.visible)) {
      this.tab.fit ??= DEFAULT_FIT;
      this.tab.attachView(this);
      void this.tab.open();
    }
  }

  // ─── TabView ───

  post(msg: ToWebview): void {
    if (this.panelOpen && !this.disposed) void this.panel.webview.postMessage(msg);
  }

  setTitle(title: string): void {
    if (this.panelOpen && !this.disposed && title.trim()) this.panel.title = tabTitle(title);
  }

  close(): void {
    if (this.panelOpen && !this.disposed) this.panel.dispose();
  }

  // 활성인 채로 연 새 탭은 id가 생긴 뒤에야 사이드바 목록 선택을 맞출 수 있다.
  sessionAssigned(sessionId: string): void {
    if (this.panelOpen && !this.disposed && this.panel.active) chatPanelEvents.fire({ sessionId });
  }

  get sessionId(): string {
    return this.tab.sessionId ?? '';
  }

  // preserveFocus를 켜면 이 탭이 자기 그룹에서 앞으로 나오되 키보드 포커스는 있던 자리에 남는다.
  reveal(preserveFocus = false): void {
    if (this.panelOpen && !this.disposed) {
      this.openedBehind = false;
      this.markFront();
      this.panel.reveal(undefined, preserveFocus);
    }
  }

  // ─── 닫기(spec/02 2.2절) ───
  //
  // 웹뷰 탭의 닫기는 가로챌 수 없다. VS Code가 주는 것은 닫힌 뒤에 오는 onDidDispose 하나뿐이다.
  // 그래서 닫힌 직후에 묻고, 취소를 고르면 탭을 다시 연다. 세션은 core에 붙은 채 돈다.
  private async onPanelClosed(): Promise<void> {
    if (this.disposed) return;
    const result = await this.tab.requestClose({
      shuttingDown,
      askDisabled: !vscode.workspace.getConfiguration('ergane').get<boolean>('session.confirmClose', true),
      ask: async (title) => {
        // '닫기'를 첫 단추로 둬 IDE의 기본 단추 색을 받는다. '취소'는 IDE가 붙이는 취소 자리를
        // 대신해 Esc와 창 닫기도 '취소'가 된다.
        const closeItem: vscode.MessageItem = { title: vscode.l10n.t('Close') };
        const cancelItem: vscode.MessageItem = { title: vscode.l10n.t('Cancel'), isCloseAffordance: true };
        const answer = await vscode.window.showWarningMessage(
          vscode.l10n.t('"{0}" is still working. Close it?', title),
          { modal: true, detail: vscode.l10n.t('Closing ends the session and stops the work in progress.') },
          closeItem,
          cancelItem,
        );
        return answer === closeItem;
      },
    });
    if (result === 'closed') {
      this.disposed = true;
      panels.delete(this);
      ChatPanel.untrack(this);
      ChatPanel.checkUnlockLater(this.lastColumn);
      return;
    }
    await this.reattach();
  }

  // 취소를 골랐거나 고정된 세션인 경우. 닫히기 직전 자리에 새 탭을 열고, 웹뷰가 서면 open으로 snapshot부터 다시 그린다.
  // 확인 창이 떠 있던 동안 그룹 수는 이미 줄어 있다 — 닫힌 직후에는 아직 안 줄었을 때가 있다.
  private async reattach(): Promise<void> {
    const assets = env!.assets;
    let plan = planRestore(this.place, vscode.window.tabGroups.all.length);
    if (plan.kind === 'insert') {
      try {
        await vscode.commands.executeCommand(FOCUS_GROUP[plan.neighbor - 1]);
        await vscode.commands.executeCommand(
          plan.side === 'right' ? 'workbench.action.newGroupRight' : 'workbench.action.newGroupLeft',
        );
        await vscode.commands.executeCommand('vscode.setEditorLayout', plan.layout);
      } catch (err) {
        output.warn(`닫힌 자리 되살리기 실패, 원래 규칙으로 연다: ${String(err)}`);
        plan = { kind: 'fallback' };
      }
    }
    if (plan.kind === 'fallback') {
      const placed = await ChatPanel.enqueuePlace(() => ChatPanel.placeWebview(assets, this.tab.title, false));
      this.panel = placed.panel;
    } else {
      this.panel = ChatPanel.createPanel(assets, this.tab.title, plan.column, false);
    }
    this.lastColumn = this.panel.viewColumn;
    this.openedBehind = false;
    this.markFront();
    this.panelOpen = true;
    this.focusOnReady = true;
    this.wirePanel();
    try {
      // 새로 연 탭이 활성이다. 순서를 되돌리는 것도 다시 만든 그룹을 잠그는 것도 활성 기준이다.
      if (plan.kind === 'join') {
        await vscode.commands.executeCommand('moveActiveEditor', { to: 'position', value: plan.index + 1 });
      } else if (plan.kind === 'insert') {
        // 그룹을 잠갔는지는 API로 읽을 수 없다. 다시 만든 그룹은 새 칸처럼 잠근다.
        await vscode.commands.executeCommand('workbench.action.lockEditorGroup');
      }
    } catch (err) {
      output.warn(`다시 연 탭 자리 맞추기 실패: ${String(err)}`);
    }
    output.log(`세션 탭 다시 열기(${plan.kind}): ${this.sessionId.slice(0, 8)}`);
  }

  // ─── 웹뷰 요청 ───

  // 끌어 놓은 파일을 core에 저장하고 돌려받은 경로를 웹뷰에 알린다. 웹뷰가 모아 dropPaths로 넣는다(spec/03 13.1절).
  private async handleAttachSave(reqId: string, name: string, base64: string, upload?: AttachmentUpload): Promise<void> {
    try {
      const insertPath = await this.tab.saveAttachment(name, base64, upload);
      if (!upload || upload.last) output.log(`attachment saved: "${insertPath}"`);
      void this.panel.webview.postMessage({ type: 'attachSaved', reqId, path: insertPath });
    } catch (err) {
      output.warn(`attachment save failed: ${errorText(err)}`);
      void this.panel.webview.postMessage({ type: 'attachSaved', reqId, path: null });
    }
  }

  private async listSessions(): Promise<SessionListItem[]> {
    const workspaceId = env?.hub.api.workspace()?.workspaceId;
    if (!workspaceId) return [];
    try {
      return await env!.hub.api.session.list({ workspaceId });
    } catch (e) {
      output.warn(`세션 목록을 받지 못했다: ${errorText(e)}`);
      return [];
    }
  }

  private async handleGetSessions(): Promise<void> {
    const workspaceId = env?.hub.api.workspace()?.workspaceId ?? '';
    const sessions = (await this.listSessions()).map((s) => ({
      sessionId: s.sessionId,
      workspaceId,
      name: sessionLabel(s),
      model: s.model ?? '',
      active: s.running,
      lastActiveAt: s.lastChattedAt ?? s.createdAt,
    }));
    void this.panel.webview.postMessage({ type: 'sessions', sessions });
  }

  // 웹뷰 메시지는 세션을 '지목'만 한다. 이 창 워크스페이스의 목록에 실재하는 세션일 때만 그 목록 줄로 명령을 부른다.
  private async runSessionCommand(command: string, workspaceId: unknown, sessionId: unknown): Promise<void> {
    if (workspaceId !== env?.hub.api.workspace()?.workspaceId) {
      output.warn('chatPanel: webview 메시지의 workspaceId가 이 창 워크스페이스와 다르다 — 무시');
      return;
    }
    const item = (await this.listSessions()).find((s) => s.sessionId === sessionId);
    if (!item) {
      output.warn('chatPanel: webview 메시지가 지목한 세션이 워크스페이스에 없다 — 무시');
      return;
    }
    await vscode.commands.executeCommand(command, item);
    if (command !== 'ergane.openSession' && this.panelOpen) await this.handleGetSessions();
  }

  private buildHtml(): string {
    const webview = this.panel.webview;
    const assets = env!.assets;
    const vendor = (...seg: string[]) => webview.asWebviewUri(vscode.Uri.joinPath(assets, 'out', 'vendor', '@xterm', ...seg));
    const xtermCss = vendor('xterm', 'css', 'xterm.css');
    const xtermJs = vendor('xterm', 'lib', 'xterm.js');
    const fitJs = vendor('addon-fit', 'lib', 'addon-fit.js');
    const webglJs = vendor('addon-webgl', 'lib', 'addon-webgl.js');
    const unicode11Js = vendor('addon-unicode11', 'lib', 'addon-unicode11.js');
    const terminalJs = webview.asWebviewUri(vscode.Uri.joinPath(assets, 'out', 'terminal', 'terminalWebview.js'));
    const nonce = getNonce();
    const harness = this.tab.harness ?? 'claude';
    const modelLabel = this.tab.harness ? cliDisplayName(this.tab.harness) : 'CLI';
    // TUI 부팅 대기 화면용 에셋 — 하니스 로고 + Ergane 마크(데스크톱과 공통 디자인).
    const loadingLogo = webview.asWebviewUri(vscode.Uri.joinPath(assets, 'media', 'logos', `${harness}.svg`));
    // 브랜드 마크는 테마에 맞춰 변형 선택 — 컬러(주황/보라/파랑)는 유지, 계단 회색만 명/암 적응.
    const isLightTheme =
      vscode.window.activeColorTheme.kind === vscode.ColorThemeKind.Light ||
      vscode.window.activeColorTheme.kind === vscode.ColorThemeKind.HighContrastLight;
    const brandMark = webview.asWebviewUri(
      vscode.Uri.joinPath(assets, 'media', isLightTheme ? 'mark-light.svg' : 'mark-dark.svg'),
    );

    // 창을 다시 열 때 탭을 되살리는 상태. 세션 id는 새 세션이면 create 답 뒤에 'state' 메시지로 온다.
    // '<'를 유니코드 이스케이프로 바꿔 값이 script 블록을 벗어나지 못하게 한다.
    const restoreState = JSON.stringify(this.tab.restoreState()).replace(/</g, '\\u003c');
    // 세션 목록 스크립트가 쓰는 문구. 웹뷰 JS는 vscode.l10n을 못 부르므로 번역본을 JSON으로 넘긴다.
    const l10nScript = JSON.stringify({
      noSessions: vscode.l10n.t('No sessions found'),
      rename: vscode.l10n.t('Rename'),
      remove: vscode.l10n.t('Delete'),
      active: vscode.l10n.t('Running'),
      readFailed: vscode.l10n.t('Couldn’t read the dropped file'),
      noPath: vscode.l10n.t('No file path found in this drop'),
      skippedOne: vscode.l10n.t('Skipped {0} file that couldn’t be read'),
      skippedMany: vscode.l10n.t('Skipped {0} files that couldn’t be read'),
    }).replace(/</g, '\\u003c');

    return /*html*/ `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8"/>
  <meta http-equiv="Content-Security-Policy"
    content="default-src 'none'; style-src ${webview.cspSource} 'nonce-${nonce}'; script-src 'nonce-${nonce}'; img-src ${webview.cspSource}; font-src ${webview.cspSource};">
  <meta name="viewport" content="width=device-width, initial-scale=1.0"/>
  <link rel="stylesheet" href="${xtermCss}" />
  <style nonce="${nonce}">
    * { margin: 0; padding: 0; box-sizing: border-box; }
    body {
      background: var(--vscode-panel-background, var(--vscode-editor-background, #1e1e1e));
      overflow: hidden;
      display: flex;
      flex-direction: column;
      height: 100vh;
    }
    :root { --accent: ${modelColors.claude}; }
    body[data-model="codex"] { --accent: ${modelColors.codex}; }
    body[data-model="agy"] { --accent: ${modelColors.agy}; }
    body[data-model="opencode"] { --accent: ${modelColors.opencode}; }
    body[data-model="opencode"]:is(.vscode-light, .vscode-high-contrast-light) { --accent: ${lightColors.opencode}; }
    body[data-model="hermes"] { --accent: ${modelColors.hermes}; }
    body[data-model="hermes"]:is(.vscode-light, .vscode-high-contrast-light) { --accent: ${lightColors.hermes}; }
    .title { font-weight: 500; font-size: 12px; color: #fff; }
    .header {
      display: flex;
      align-items: center;
      gap: 8px;
      padding: 2px 12px;
      background: var(--vscode-panel-background, var(--vscode-editor-background, #1e1e1e));
      border-bottom: 1px solid var(--vscode-panel-border, var(--vscode-editorGroupHeader-tabsBorder, #333));
      flex-shrink: 0;
      position: relative;
    }
    .header .badge {
      font-size: 11px;
      font-weight: 800;
      letter-spacing: .2px;
      padding: 1px 6px;
      border-radius: 999px;
      background: var(--accent);
      color: #1b1b1d;
    }
    .header .sp { flex: 1; }
    .hbtn {
      background: none;
      border: none;
      color: var(--vscode-foreground);
      cursor: pointer;
      width: 30px;
      height: 30px;
      border-radius: 7px;
      display: inline-flex;
      align-items: center;
      justify-content: center;
      padding: 0;
    }
    .hbtn:hover {
      background: var(--vscode-toolbar-hoverBackground, rgba(255,255,255,0.1));
    }

    /* Session dropdown panel */
    .session-panel {
      display: none;
      position: absolute;
      top: 100%;
      right: 8px;
      width: 320px;
      max-height: 400px;
      background: var(--vscode-editorWidget-background, #252526);
      border: 1px solid var(--vscode-widget-border, #444);
      border-radius: 8px;
      box-shadow: 0 8px 24px rgba(0,0,0,0.4);
      z-index: 100;
      overflow: hidden;
      flex-direction: column;
    }
    .session-panel.open { display: flex; }
    .sp-search {
      padding: 8px;
      border-bottom: 1px solid var(--vscode-widget-border, #333);
    }
    .sp-search input {
      width: 100%;
      padding: 6px 8px 6px 28px;
      border: 1px solid var(--vscode-input-border, #444);
      border-radius: 6px;
      background: var(--vscode-input-background, #1e1e1e);
      color: var(--vscode-input-foreground, #ccc);
      font-size: 12px;
      outline: none;
    }
    .sp-search input:focus { border-color: var(--vscode-focusBorder, #007fd4); }
    .sp-search-wrap {
      position: relative;
    }
    .sp-search-wrap svg {
      position: absolute;
      left: 8px;
      top: 50%;
      transform: translateY(-50%);
      width: 14px;
      height: 14px;
      fill: var(--vscode-descriptionForeground);
      pointer-events: none;
    }
    .sp-list {
      overflow-y: auto;
      max-height: 320px;
      padding: 4px 0;
    }
    .sp-item {
      display: flex;
      align-items: center;
      gap: 8px;
      padding: 6px 12px;
      cursor: pointer;
      font-size: 12px;
      color: var(--vscode-foreground);
    }
    .sp-item:hover { background: var(--vscode-list-hoverBackground, rgba(255,255,255,0.06)); }
    .sp-item.active { background: var(--vscode-list-activeSelectionBackground, #094771); }
    .sp-item-name { flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .sp-item-desc {
      font-size: 11px;
      color: var(--vscode-descriptionForeground);
      white-space: nowrap;
    }
    .sp-item-actions {
      display: none;
      gap: 2px;
    }
    .sp-item:hover .sp-item-actions { display: flex; }
    .sp-item:hover .sp-item-desc { display: none; }
    .sp-item-actions button {
      background: transparent;
      border: none;
      color: var(--vscode-descriptionForeground);
      cursor: pointer;
      width: 24px;
      height: 24px;
      border-radius: 4px;
      display: flex;
      align-items: center;
      justify-content: center;
      padding: 0;
    }
    .sp-item-actions button:hover {
      background: rgba(255,255,255,0.1);
      color: var(--vscode-foreground);
    }
    .sp-item-actions button svg { width: 14px; height: 14px; fill: currentColor; }
    .sp-empty {
      padding: 20px;
      text-align: center;
      color: var(--vscode-descriptionForeground);
      font-size: 12px;
    }
    .sp-overlay {
      display: none;
      position: fixed;
      inset: 0;
      z-index: 99;
    }
    .sp-overlay.open { display: block; }

    /* New session model panel */
    .model-panel {
      display: none;
      position: absolute;
      top: 100%;
      right: 8px;
      width: 180px;
      background: var(--vscode-editorWidget-background, #252526);
      border: 1px solid var(--vscode-widget-border, #444);
      border-radius: 8px;
      box-shadow: 0 8px 24px rgba(0,0,0,0.4);
      z-index: 100;
      overflow: hidden;
      padding: 4px 0;
    }
    .model-panel.open { display: block; }
    .mp-item {
      display: flex;
      align-items: center;
      gap: 6px;
      padding: 7px 10px;
      cursor: pointer;
      font-size: 12px;
      color: var(--vscode-foreground);
    }
    .mp-item:hover { background: var(--vscode-list-hoverBackground, rgba(255,255,255,0.06)); }
    .mp-item-dot {
      width: 7px;
      height: 7px;
      border-radius: 50%;
      flex-shrink: 0;
    }
    .mp-item[data-model="claude"] .mp-item-dot { background: ${modelColors.claude}; }
    .mp-item[data-model="codex"] .mp-item-dot { background: ${modelColors.codex}; }
    .mp-item[data-model="agy"] .mp-item-dot { background: ${modelColors.agy}; }
    .mp-item[data-model="opencode"] .mp-item-dot { background: ${modelColors.opencode}; }
    body:is(.vscode-light, .vscode-high-contrast-light) .mp-item[data-model="opencode"] .mp-item-dot { background: ${lightColors.opencode}; }
    .mp-item[data-model="hermes"] .mp-item-dot { background: ${modelColors.hermes}; }
    body:is(.vscode-light, .vscode-high-contrast-light) .mp-item[data-model="hermes"] .mp-item-dot { background: ${lightColors.hermes}; }
    .mp-item-name { flex: 1; }
    .mp-item-desc {
      font-size: 11px;
      color: var(--vscode-descriptionForeground);
    }

    #terminal-container {
      flex: 1;
      overflow: hidden;
      background: var(--vscode-panel-background, var(--vscode-editor-background, #1e1e1e));
      position: relative;
    }
    #terminal-container.drop-active::after,
    #terminal-container.drop-report::after {
      content: ${JSON.stringify(vscode.l10n.t('Hold Shift and drop to insert paths'))};
      position: absolute;
      inset: 8px;
      border: 2px dashed var(--vscode-focusBorder, #007acc);
      background: rgba(0,122,204,0.08);
      color: var(--vscode-foreground);
      display: flex;
      align-items: center;
      justify-content: center;
      pointer-events: none;
      z-index: 50;
      font-size: 13px;
    }
    /* 드롭 결과를 잠깐 띄운다 — 실패가 조용히 지나가지 않게. */
    #terminal-container.drop-report::after {
      content: attr(data-drop-msg);
      border-style: solid;
    }
    .xterm { height: 100%; }
    .xterm-viewport { background-color: inherit !important; }

    /* TUI 부팅 대기 — 데스크톱과 공통 디자인. 첫 PTY 출력 도착 시 숨김. */
    #ab-loading {
      position: absolute;
      inset: 0;
      z-index: 40;
      background: var(--vscode-panel-background, var(--vscode-editor-background, #1e1e1e));
      opacity: 1;
      transition: opacity 240ms ease-out;
      pointer-events: none;
    }
    #ab-loading.hidden { opacity: 0; }
    .ab-loading-brand {
      position: absolute;
      top: 18px;
      left: 50%;
      transform: translateX(-50%);
      display: flex;
      align-items: center;
      gap: 6px;
      opacity: 0.72;
    }
    .ab-loading-brand img { width: 13px; height: 12px; display: block; }
    .ab-loading-brand span {
      font-size: 12.5px;
      font-weight: 600;
      letter-spacing: 0.01em;
      color: var(--vscode-foreground);
    }
    .ab-loading-center {
      position: absolute;
      inset: 0;
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
    }
    .ab-loading-mark {
      position: relative;
      width: 72px;
      height: 72px;
      display: flex;
      align-items: center;
      justify-content: center;
      margin-bottom: 18px;
    }
    .ab-loading-pulse {
      position: absolute;
      inset: -8px;
      border-radius: 50%;
      background: var(--accent);
      opacity: 0.22;
      filter: blur(14px);
      animation: ab-loading-pulse 1.7s ease-in-out infinite;
    }
    @keyframes ab-loading-pulse {
      0%, 100% { transform: scale(0.86); opacity: 0.14; }
      50% { transform: scale(1.06); opacity: 0.3; }
    }
    .ab-loading-logo { position: relative; z-index: 1; width: 56px; height: 56px; display: block; }
    .ab-loading-label {
      font-size: 16px;
      font-weight: 600;
      color: var(--vscode-foreground);
      letter-spacing: 0.01em;
      margin-bottom: 7px;
    }
    .ab-loading-sub { font-size: 11.5px; color: var(--vscode-descriptionForeground); letter-spacing: 0.01em; }
  </style>
</head>
<body data-model="${harness}">
  <div class="sp-overlay" id="spOverlay"></div>
  <div class="header">
    <span class="title">Ergane</span>
    <span class="badge">${escapeHtml(modelLabel)}</span>
    <span class="sp"></span>
    <button id="btnSelectSession" class="hbtn" title="${escapeHtml(vscode.l10n.t('History'))}">
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>
    </button>
    <button id="btnNewSession" class="btn-new hbtn" title="${escapeHtml(vscode.l10n.t('New session'))}">
      <svg width="23" height="23" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg>
    </button>
    <div class="session-panel" id="sessionPanel">
      <div class="sp-search">
        <div class="sp-search-wrap">
          <svg viewBox="0 0 16 16"><path d="M11.742 10.344a6.5 6.5 0 1 0-1.397 1.398h-.001l3.85 3.85a1 1 0 0 0 1.415-1.414l-3.85-3.85zm-5.242.156a5 5 0 1 1 0-10 5 5 0 0 1 0 10z"/></svg>
          <input type="text" id="spSearchInput" placeholder="${escapeHtml(vscode.l10n.t('Search sessions'))}" />
        </div>
      </div>
      <div class="sp-list" id="spList"></div>
    </div>
    <div class="model-panel" id="modelPanel">
      <div class="mp-item" data-model="claude">
        <span class="mp-item-dot"></span>
        <span class="mp-item-name">Claude</span>
        <span class="mp-item-desc">Anthropic</span>
      </div>
      <div class="mp-item" data-model="codex">
        <span class="mp-item-dot"></span>
        <span class="mp-item-name">Codex</span>
        <span class="mp-item-desc">OpenAI</span>
      </div>
      <div class="mp-item" data-model="agy">
        <span class="mp-item-dot"></span>
        <span class="mp-item-name">Antigravity</span>
        <span class="mp-item-desc">Google</span>
      </div>
      <div class="mp-item" data-model="opencode">
        <span class="mp-item-dot"></span>
        <span class="mp-item-name">OpenCode</span>
        <span class="mp-item-desc"></span>
      </div>
      <div class="mp-item" data-model="hermes">
        <span class="mp-item-dot"></span>
        <span class="mp-item-name">Hermes</span>
        <span class="mp-item-desc"></span>
      </div>
    </div>
  </div>
  <div id="terminal-container">
    <div id="ab-loading">
      <div class="ab-loading-brand">
        <img src="${brandMark}" alt="" />
        <span>Ergane</span>
      </div>
      <div class="ab-loading-center">
        <div class="ab-loading-mark">
          <div class="ab-loading-pulse"></div>
          <img class="ab-loading-logo" src="${loadingLogo}" alt="" />
        </div>
        <div class="ab-loading-label">${escapeHtml(modelLabel)}</div>
        <div class="ab-loading-sub">${escapeHtml(vscode.l10n.t('Starting {0}', modelLabel))}</div>
      </div>
    </div>
  </div>

  <script nonce="${nonce}" src="${xtermJs}"></script>
  <script nonce="${nonce}" src="${fitJs}"></script>
  <script nonce="${nonce}" src="${webglJs}"></script>
  <script nonce="${nonce}" src="${unicode11Js}"></script>
  <script nonce="${nonce}" src="${terminalJs}"></script>
  <script nonce="${nonce}">
    const vscode = acquireVsCodeApi();
    const restored = ${restoreState};
    const L = ${l10nScript};
    const fmt = (s, v) => String(s).split('{0}').join(String(v));
    if (restored) vscode.setState(restored);
    let ownSessionId = restored ? restored.sessionId : '';

    // VS Code 테마 변수를 읽어 xterm theme 객체를 구성. IDE 테마가 바뀌면 MutationObserver가
    // body의 style/class 변화를 감지해 term.options.theme를 다시 할당, 라이브로 색상 갱신.
    function cssVar(name, fallback) {
      const v = getComputedStyle(document.body).getPropertyValue(name).trim();
      return v || fallback;
    }
    function buildTheme() {
      return {
        background: cssVar('--vscode-terminal-background',
                    cssVar('--vscode-panel-background',
                    cssVar('--vscode-editor-background', '#1e1e1e'))),
        foreground: cssVar('--vscode-terminal-foreground',
                    cssVar('--vscode-editor-foreground', '#d4d4d4')),
        cursor: cssVar('--vscode-terminalCursor-foreground', '#aeafad'),
        cursorAccent: cssVar('--vscode-terminalCursor-background', '#1e1e1e'),
        selectionBackground: cssVar('--vscode-terminal-selectionBackground', '#264f78'),
        black: cssVar('--vscode-terminal-ansiBlack', '#000000'),
        red: cssVar('--vscode-terminal-ansiRed', '#cd3131'),
        green: cssVar('--vscode-terminal-ansiGreen', '#0dbc79'),
        yellow: cssVar('--vscode-terminal-ansiYellow', '#e5e510'),
        blue: cssVar('--vscode-terminal-ansiBlue', '#2472c8'),
        magenta: cssVar('--vscode-terminal-ansiMagenta', '#bc3fbc'),
        cyan: cssVar('--vscode-terminal-ansiCyan', '#11a8cd'),
        white: cssVar('--vscode-terminal-ansiWhite', '#e5e5e5'),
        brightBlack: cssVar('--vscode-terminal-ansiBrightBlack', '#666666'),
        brightRed: cssVar('--vscode-terminal-ansiBrightRed', '#f14c4c'),
        brightGreen: cssVar('--vscode-terminal-ansiBrightGreen', '#23d18b'),
        brightYellow: cssVar('--vscode-terminal-ansiBrightYellow', '#f5f543'),
        brightBlue: cssVar('--vscode-terminal-ansiBrightBlue', '#3b8eea'),
        brightMagenta: cssVar('--vscode-terminal-ansiBrightMagenta', '#d670d6'),
        brightCyan: cssVar('--vscode-terminal-ansiBrightCyan', '#29b8db'),
        brightWhite: cssVar('--vscode-terminal-ansiBrightWhite', '#ffffff'),
      };
    }

    const term = new Terminal({
      fontFamily: ${JSON.stringify(terminalFonts)}[ErganeTerminal.hostOs],
      ...ErganeTerminal.xtermPtyOptions(${JSON.stringify(env!.hub.platform ?? null)}),
      fontSize: 13,
      lineHeight: 1.2,
      theme: buildTheme(),
      cursorBlink: true,
      allowProposedApi: true,
      drawBoldTextInBrightColors: true,
    });

    // 테마 변경 라이브 갱신 — VS Code는 테마 전환 시 body의 inline style(CSS 변수)을 갱신.
    // attributes 관찰로 그 시점에 xterm theme 재할당. 짧은 burst 무시용 디바운스 50ms.
    let themeUpdateTimer = null;
    const themeObserver = new MutationObserver(() => {
      if (themeUpdateTimer) clearTimeout(themeUpdateTimer);
      themeUpdateTimer = setTimeout(() => { term.options.theme = buildTheme(); }, 50);
    });
    themeObserver.observe(document.body, { attributes: true, attributeFilter: ['style', 'class'] });

    const unicode11Addon = new Unicode11Addon.Unicode11Addon();
    term.loadAddon(unicode11Addon);
    term.unicode.activeVersion = '11';

    const fitAddon = new FitAddon.FitAddon();
    term.loadAddon(fitAddon);

    const container = document.getElementById('terminal-container');
    term.open(container);

    try {
      const webglAddon = new WebglAddon.WebglAddon();
      webglAddon.onContextLoss(() => { webglAddon.dispose(); });
      term.loadAddon(webglAddon);
    } catch (e) {
      console.warn('WebGL addon failed, using canvas renderer', e);
    }

    // 입력 규칙(Shift+Enter → ESC CR, 한글 조합 중 Shift+Enter는 조합 글자가 나간 직후)은 데스크톱 앱과 같은 코드다
    // (packages/ui/src/terminal/input.ts → out/terminal/terminalWebview.js).
    const clipboard = ErganeTerminal.hostOs === 'windows' ? ErganeTerminal.attachWindowsClipboard(term, undefined, { vscode: true }) : null;
    ErganeTerminal.attachInputRules(term, (data) => vscode.postMessage({ type: 'input', data }), (event) => clipboard ? clipboard.onKey(event) : true);

    // 키보드 포커스 위치를 확장에 알린다 — 서브 칸을 끼운 뒤 포커스를 돌려줄 탭을 고르는 데 쓴다.
    // 포커스를 받았는데 쥔 요소가 없으면 터미널에 넘긴다. IDE가 탭에 포커스를 줘도 웹뷰 안에서는
    // 본문이 쥐고 있을 때가 있어, 그대로 두면 입력이 어디에도 안 들어간다.
    window.addEventListener('focus', () => {
      vscode.postMessage({ type: 'focus', focused: true });
      if (!document.activeElement || document.activeElement === document.body) term.focus();
    });
    window.addEventListener('blur', () => {
      vscode.postMessage({ type: 'focus', focused: false });
    });


    // PTY 크기로 그린다(spec/03 7.3절, 규칙은 데스크톱과 같은 packages/ui/src/terminal/layout.ts). 창 크기(기본 글자
    // 크기로 들어가는 열·행)는 따로 호스트에 알린다 — core가 크기 주인을 정해 PTY 크기를 바꾸고 session.size로 알려 준다.
    // 받은 PTY 크기가 마지막으로 알린 크기(lastFit)면 이 화면이 주인이라, 창이 바뀌면 창 크기로 바로 그린다.
    // 뒤로 열린 탭이 가려져 컨테이너가 0×0일 때 addon-fit은 2×1을 돌려주므로, 크기가 잡히기 전에는 잴 수 없음(undefined)으로 둔다.
    const BASE_FONT_SIZE = 13;
    let pty = null;
    let owned = false;
    function layout() {
      return ErganeTerminal.layoutToPty(term, fitAddon, BASE_FONT_SIZE, pty, owned);
    }
    function setPtySize(cols, rows) {
      pty = { cols, rows };
      owned = ErganeTerminal.ownsPty(pty, lastFit);
      layout();
    }

    // 창 크기를 끄는 중에는 매 프레임 바뀐다. 그때마다 알리면 PTY 크기가 연달아 바뀌어 하니스가 중간 폭마다
    // 화면을 다시 그리고 스크롤백에 깨진 조각이 쌓인다. 그리기는 바로 하고 알림은 마지막 한 번만 한다.
    // 가려진 탭이 처음 보일 때(lastFit === null)는 끄는 중이 아니므로 지연 없이 바로 알린다.
    const FIT_NOTIFY_DEBOUNCE_MS = 200;
    let fitTimer = null;
    let lastFit = null;
    function onResize() {
      const fit = layout();
      if (!fit) return;
      if (fitTimer) clearTimeout(fitTimer);
      if (!lastFit) {
        lastFit = fit;
        vscode.postMessage({ type: 'fit', cols: fit.cols, rows: fit.rows });
        return;
      }
      fitTimer = setTimeout(() => {
        fitTimer = null;
        const next = layout();
        if (!next || (lastFit && lastFit.cols === next.cols && lastFit.rows === next.rows)) return;
        lastFit = next;
        vscode.postMessage({ type: 'fit', cols: next.cols, rows: next.rows });
      }, FIT_NOTIFY_DEBOUNCE_MS);
    }
    window.addEventListener('resize', onResize);
    if (typeof ResizeObserver === 'function') {
      new ResizeObserver(onResize).observe(container);
    }

    // Shift+Drag-and-drop file attach — document-level capture phase로 IDE 핸들러보다 먼저 가로채야 작동.
    // VSCode webview는 sandboxed iframe이라 container-level listener는 IDE가 흡수함.
    function decodeFileUri(s) {
      const t = (s || '').trim();
      if (!t || t.startsWith('#')) return '';
      return ErganeTerminal.fromFileUrl(t) || (ErganeTerminal.isAbsolute(t) ? ErganeTerminal.readPath(t) : '');
    }
    function hasFileLikeType(types) {
      if (!types) return false;
      for (let i = 0; i < types.length; i++) {
        const t = types[i];
        if (t === 'Files' || t === 'text/uri-list' || t === 'text/plain') return true;
        // VS Code 내부 드래그 — 탐색기·편집기 탭이 저마다 다른 이름을 싣는다.
        if (t.includes('resource-urls') || t.includes('codeeditors') || t.indexOf('application/vnd.code') === 0) return true;
      }
      return false;
    }

    // 첨부 조각 하나를 base64로 읽는다.
    function readPart(blob) {
      return new Promise((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => {
          const result = reader.result;
          const comma = typeof result === 'string' ? result.indexOf(',') : -1;
          if (comma < 0) reject(new Error('read'));
          else resolve(result.slice(comma + 1));
        };
        reader.onerror = () => reject(new Error('read'));
        reader.readAsDataURL(blob);
      });
    }
    // 조각 하나를 익스텐션에 보내고 저장 경로를 받는다. 조각마다 답을 기다리므로 시한도 조각마다다.
    function sendPart(name, part) {
      return new Promise((resolve, reject) => {
        const reqId = 'attach-' + Date.now() + '-' + Math.random().toString(36).slice(2, 8);
        let settled = false;
        const finish = (p) => {
          if (settled) return;
          settled = true;
          window.removeEventListener('message', handler);
          clearTimeout(timer);
          if (p) resolve(p);
          else reject(new Error('save'));
        };
        const handler = (ev) => {
          const m = ev.data;
          if (m && m.type === 'attachSaved' && m.reqId === reqId) finish(m.path);
        };
        window.addEventListener('message', handler);
        const timer = setTimeout(() => finish(null), 30_000);
        vscode.postMessage({ type: 'attachSave', reqId, name, base64: part.dataBase64, upload: part.upload });
      });
    }

    // Shift 래치 — 커서가 이 화면 안에 있는 동안 Shift가 한 번이라도 눌리면 그 드래그를 우리 것으로
    // 잡고, 화면을 벗어나거나 드래그가 끝날 때까지 유지한다.
    //
    // 매 이벤트마다 shiftKey를 다시 보면 마우스를 놓기 직전에 Shift가 떨어진 드롭이 씹힌다.
    // 리스너가 웹뷰 document에 있어 커서가 이 화면 위일 때만 이벤트가 오므로, 래치의 유효 범위는
    // 자연히 이 패널로 한정된다 — 편집기나 탐색기 위의 드래그는 애초에 우리에게 오지 않는다.
    let dragLatched = false;
    let dragDepth = 0;
    let dropReportTimer = null;

    function releaseDrag() {
      dragLatched = false;
      dragDepth = 0;
      container.classList.remove('drop-active');
    }
    // 이미 잡은 드래그면 Shift와 타입을 다시 묻지 않는다.
    function latchDrag(e) {
      if (!dragLatched && e.shiftKey && hasFileLikeType(e.dataTransfer && e.dataTransfer.types)) {
        dragLatched = true;
      }
      return dragLatched;
    }
    // 드롭 결과를 잠깐 띄운다. 실패가 로그에만 남고 화면은 조용한 상태를 없앤다.
    function reportDrop(msg) {
      container.dataset.dropMsg = msg;
      container.classList.add('drop-report');
      if (dropReportTimer) clearTimeout(dropReportTimer);
      dropReportTimer = setTimeout(() => container.classList.remove('drop-report'), 2600);
    }

    document.addEventListener('dragenter', (e) => {
      dragDepth++;
      if (!latchDrag(e)) return;
      e.preventDefault();
      e.stopPropagation();
      container.classList.add('drop-active');
    }, true);
    document.addEventListener('dragover', (e) => {
      if (!latchDrag(e)) return;
      e.preventDefault();
      e.stopPropagation();
      if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy';
      container.classList.add('drop-active');
    }, true);
    document.addEventListener('dragleave', () => {
      // 진입·이탈 깊이로 판단한다. relatedTarget은 웹뷰 안에서 요소를 넘나들 때도 null로 와서,
      // 그것만 보면 드래그 중에 표시가 깜빡이고 래치가 엉뚱하게 풀린다.
      dragDepth = Math.max(0, dragDepth - 1);
      if (dragDepth === 0) releaseDrag();
    }, true);
    document.addEventListener('dragend', releaseDrag, true);
    window.addEventListener('blur', releaseDrag);

    document.addEventListener('drop', (e) => {
      const latched = dragLatched;
      releaseDrag();
      if (!latched) return;
      const dt = e.dataTransfer;
      if (!dt) return;
      const types = Array.from(dt.types || []);
      e.preventDefault();
      e.stopPropagation();

      const paths = new Set();
      const pending = [];
      let failed = 0;

      // 1a. File.path가 있으면 직접 사용 (Electron 일부 환경에서만 노출)
      if (dt.files) {
        for (let i = 0; i < dt.files.length; i++) {
          const f = dt.files[i];
          if (f.path) paths.add(f.path);
        }
      }
      // 1b. Sandboxed webview — 파일을 조각으로 읽어 익스텐션에 차례로 보내고(core가 이어 붙인다) 저장 경로를 받는다.
      // 크기 상한이 없다(packages/ui/src/terminal/attach.ts).
      if (dt.files && paths.size === 0) {
        for (let i = 0; i < dt.files.length; i++) {
          const f = dt.files[i];
          pending.push(
            ErganeTerminal.sendInParts(
              ErganeTerminal.partsOf(f.size, (offset, length) => readPart(f.slice(offset, offset + length))),
              (part) => sendPart(f.name, part),
            ).then((p) => { paths.add(p); }, () => { failed++; }),
          );
        }
      }

      // 2. VSCode internal types — items.getAsString (async)
      if (dt.items) {
        for (let i = 0; i < dt.items.length; i++) {
          const item = dt.items[i];
          const type = item.type;
          if (item.kind !== 'string') continue;
          if (type !== 'text/uri-list' && type !== 'text/plain' && !type.includes('resource-urls') && !type.includes('codeeditors')) continue;
          pending.push(new Promise((resolve) => {
            item.getAsString((data) => {
              if (!data) return resolve();
              // JSON 배열 시도 (resource-urls / codeeditors)
              try {
                const j = JSON.parse(data);
                if (Array.isArray(j)) {
                  for (const x of j) {
                    if (typeof x === 'string') {
                      const p = decodeFileUri(x);
                      if (p) paths.add(p);
                    } else if (x && typeof x === 'object') {
                      const r = x.resource;
                      const u = (r && (r.external || r.fsPath || r.path)) || x.external || x.fsPath || x.path;
                      if (typeof u === 'string') {
                        const p = decodeFileUri(u);
                        if (p) paths.add(p);
                      }
                    }
                  }
                  return resolve();
                }
              } catch {}
              // plain text / uri-list (multi-line)
              for (const line of data.split(/\\r?\\n/)) {
                const p = decodeFileUri(line);
                if (p) paths.add(p);
              }
              resolve();
            });
          }));
        }
      }

      Promise.all(pending).then(() => {
        if (paths.size === 0) {
          reportDrop(failed > 0 ? L.readFailed : L.noPath);
          vscode.postMessage({ type: 'log', data: 'DnD: no paths extracted — failed=' + failed + ' types=' + JSON.stringify(types) });
          return;
        }
        if (failed > 0) {
          reportDrop(fmt(failed > 1 ? L.skippedMany : L.skippedOne, failed));
          vscode.postMessage({ type: 'log', data: 'DnD: ' + failed + ' file(s) failed, ' + paths.size + ' inserted' });
        }
        // 끌어 놓은 경로는 작업 폴더를 아는 익스텐션 쪽이 입력 글자로 만든다(insertion이 하니스별 그림·@경로를 정한다).
        vscode.postMessage({ type: 'dropPaths', paths: Array.from(paths) });
      });
    }, true);


    // --- Panels ---
    const sessionPanel = document.getElementById('sessionPanel');
    const modelPanel = document.getElementById('modelPanel');
    const spOverlay = document.getElementById('spOverlay');
    const spList = document.getElementById('spList');
    const spSearchInput = document.getElementById('spSearchInput');
    let allSessions = [];

    function togglePanel(open) {
      const isOpen = open !== undefined ? open : !sessionPanel.classList.contains('open');
      modelPanel.classList.remove('open');
      sessionPanel.classList.toggle('open', isOpen);
      spOverlay.classList.toggle('open', isOpen);
      if (isOpen) {
        spSearchInput.value = '';
        vscode.postMessage({ type: 'getSessions' });
        setTimeout(() => spSearchInput.focus(), 50);
      }
    }

    function renderSessions(sessions) {
      if (sessions.length === 0) {
        spList.innerHTML = '<div class="sp-empty">' + esc(L.noSessions) + '</div>';
        return;
      }
      spList.innerHTML = sessions.map(s => {
        const desc = s.active ? L.active : (s.lastActiveAt || '');
        return '<div class="sp-item' + (s.sessionId === ownSessionId ? ' active' : '') + '" data-sid="' + esc(s.sessionId) + '" data-wid="' + esc(s.workspaceId) + '" data-model="' + esc(s.model) + '">'
          + '<span class="sp-item-name">' + esc(s.name) + '</span>'
          + '<span class="sp-item-desc">' + esc(desc) + '</span>'
          + '<div class="sp-item-actions">'
          + '<button class="sp-rename" title="' + esc(L.rename) + '"><svg viewBox="0 0 16 16"><path d="M13.23 1h-1.46L3.52 9.25l-.16.22L1 13.59 2.41 15l4.12-2.36.22-.16L15 4.23V2.77L13.23 1zM2.41 13.59l1.51-3 1.45 1.45-2.96 1.55zm3.83-2.06L4.47 9.76l6.69-6.69 1.77 1.77-6.69 6.69z"/></svg></button>'
          + '<button class="sp-delete" title="' + esc(L.remove) + '"><svg viewBox="0 0 16 16"><path d="M10 3h3v1h-1v9l-1 1H5l-1-1V4H3V3h3l1-1h2l1 1zM9 3H7l-.5.5h3L9 3zm0 4v5H8V7h1zm-3 0v5h1V7H6z"/></svg></button>'
          + '</div></div>';
      }).join('');
    }

    function esc(s) {
      // 요소 내용뿐 아니라 속성 값(data-*)에도 쓰이므로 따옴표까지 무력화 (V-28).
      if (!s) return '';
      return String(s)
        .replace(/&/g, '&amp;')
        .replace(/</g, '&lt;')
        .replace(/>/g, '&gt;')
        .replace(/"/g, '&quot;')
        .replace(/'/g, '&#39;');
    }

    document.getElementById('btnSelectSession').addEventListener('click', (e) => {
      e.stopPropagation();
      togglePanel();
    });
    spOverlay.addEventListener('click', () => { togglePanel(false); toggleModelPanel(false); });

    spSearchInput.addEventListener('input', () => {
      const q = spSearchInput.value.toLowerCase();
      const filtered = q ? allSessions.filter(s => s.name.toLowerCase().includes(q)) : allSessions;
      renderSessions(filtered);
    });

    spList.addEventListener('click', (e) => {
      const item = e.target.closest('.sp-item');
      if (!item) return;
      const renameBtn = e.target.closest('.sp-rename');
      const deleteBtn = e.target.closest('.sp-delete');
      if (renameBtn) {
        vscode.postMessage({ type: 'renameSession', sessionId: item.dataset.sid, workspaceId: item.dataset.wid, currentName: item.querySelector('.sp-item-name').textContent });
        return;
      }
      if (deleteBtn) {
        vscode.postMessage({ type: 'deleteSession', sessionId: item.dataset.sid, workspaceId: item.dataset.wid, name: item.querySelector('.sp-item-name').textContent });
        return;
      }
      vscode.postMessage({ type: 'openSession', sessionId: item.dataset.sid, workspaceId: item.dataset.wid, model: item.dataset.model });
      togglePanel(false);
    });

    // --- Model panel ---
    function toggleModelPanel(open) {
      const isOpen = open !== undefined ? open : !modelPanel.classList.contains('open');
      sessionPanel.classList.remove('open');
      modelPanel.classList.toggle('open', isOpen);
      spOverlay.classList.toggle('open', isOpen);
    }

    document.getElementById('btnNewSession').addEventListener('click', (e) => {
      e.stopPropagation();
      toggleModelPanel();
    });

    modelPanel.addEventListener('click', (e) => {
      const item = e.target.closest('.mp-item');
      if (!item) return;
      vscode.postMessage({ type: 'newSessionWithModel', model: item.dataset.model });
      toggleModelPanel(false);
    });

    ${TERM_QUEUE_JS}
    // 쓰기가 실패하면 그린 화면을 믿을 수 없다. 호스트가 session.open으로 새 snapshot을 받아 다시 그린다.
    const termQueue = createTermQueue(term, () => vscode.postMessage({ type: 'redraw' }));

    // PTY 출력은 base64 바이트다. 바이트 그대로 넘기면 xterm이 조각 사이에 걸친 UTF-8 글자를 이어 읽는다.
    function b64ToBytes(s) {
      const bin = atob(s);
      const bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
      return bytes;
    }
    function hideLoading() {
      const loadingEl = document.getElementById('ab-loading');
      if (loadingEl) loadingEl.classList.add('hidden');
    }

    window.addEventListener('message', (e) => {
      const msg = e.data;
      if (msg.type === 'platform') {
        term.options.windowsPty = ErganeTerminal.xtermPtyOptions(msg.platform).windowsPty;
      } else if (msg.type === 'snapshot') {
        // snapshot은 그 시점 화면 전체다. 앞 출력이 다 해석된 뒤 지우고 snapshot의 크기로 맞춘 다음 그린다.
        // 출력이 있었던 세션이면 부팅 대기 화면을 거둔다.
        const bytes = b64ToBytes(msg.data);
        termQueue.snapshotArrived();
        termQueue.sync(() => {
          term.reset();
          setPtySize(msg.cols, msg.rows);
        });
        termQueue.write(bytes);
        termQueue.sync(() => termQueue.recovered());
        if (msg.seq > 0) hideLoading();
      } else if (msg.type === 'output') {
        hideLoading();
        termQueue.write(b64ToBytes(msg.data));
      } else if (msg.type === 'text') {
        hideLoading();
        termQueue.write(msg.data);
      } else if (msg.type === 'size') {
        termQueue.sync(() => setPtySize(msg.cols, msg.rows));
      } else if (msg.type === 'state') {
        vscode.setState(msg.state);
        ownSessionId = msg.state.sessionId;
      } else if (msg.type === 'sessions') {
        allSessions = msg.sessions || [];
        const q = spSearchInput.value.toLowerCase();
        const filtered = q ? allSessions.filter(s => s.name.toLowerCase().includes(q)) : allSessions;
        renderSessions(filtered);
      }
    });

    lastFit = layout();
    vscode.postMessage(
      lastFit
        ? { type: 'ready', cols: lastFit.cols, rows: lastFit.rows, measured: true }
        : { type: 'ready', cols: 0, rows: 0, measured: false },
    );
  </script>
</body>
</html>`;
  }
}

function getNonce(): string {
  // CSP nonce는 예측 불가능해야 하므로 Math.random()이 아닌 crypto 난수 사용
  return randomBytes(16).toString('base64');
}

// 호스트 쪽 HTML 이스케이프 — 웹뷰 HTML 템플릿에 끼워 넣는 표시값은 모두 이 함수를 거친다.
function escapeHtml(s: string): string {
  return s
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

// ─── 등록 ───

interface ModelChoice extends vscode.QuickPickItem {
  model: Harness;
}

const MODEL_CHOICES: ModelChoice[] = [
  { label: 'Claude', description: 'Anthropic Claude Code', model: 'claude' },
  { label: 'Codex', description: 'OpenAI Codex CLI', model: 'codex' },
  { label: 'Antigravity', description: 'Antigravity CLI', model: 'agy' },
  { label: 'OpenCode', description: 'OpenCode CLI', model: 'opencode' },
  { label: 'Hermes', description: 'Hermes Agent', model: 'hermes' },
];

function timeAgo(iso: string): string {
  return relativeTimeAgo(iso, Date.now(), relativeTimeLabels((m) => vscode.l10n.t(m)));
}

/** 세션 탭 명령·serializer와 core 이벤트(spec/03 5.5절)를 잇는다. `takeOldTabs`면 옛 이름의 세션 탭도 이어받는다(12.3절). */
export function registerSessionTabs(context: vscode.ExtensionContext, api: CoreApi, takeOldTabs = false): void {
  chatViews = takeOldTabs ? [CHAT_VIEW, OLD_CHAT_VIEW] : [CHAT_VIEW];
  const hub = new TabHub(api);
  env = { hub, assets: assetRootUri(context.extensionUri) };

  const listSessions = async (): Promise<SessionListItem[]> => {
    const workspaceId = api.workspace()?.workspaceId;
    return workspaceId ? api.session.list({ workspaceId }) : [];
  };

  // 그 세션의 탭을 앞으로 가져오거나 새로 연다. background면 열기만 하고 초점은 옮기지 않는다(session.openTab).
  // 같은 세션을 동시에 두 번 열지 않게 여는 중인 것을 쥔다.
  const opening = new Map<string, Promise<void>>();
  const showSession = (
    sessionId: string,
    background: boolean,
    known?: Partial<SessionListItem>,
  ): Promise<void> => {
    const existing = getActivePanel(sessionId);
    if (existing) {
      if (!background) existing.reveal(false);
      return Promise.resolve();
    }
    const pending = opening.get(sessionId);
    if (pending) return pending;
    const run = (async () => {
      let item: Partial<SessionListItem> | undefined = known;
      if (item?.model === undefined) {
        try {
          item = (await listSessions()).find((s) => s.sessionId === sessionId) ?? item;
        } catch (e) {
          output.warn(`세션 목록을 받지 못했다: ${errorText(e)}`);
        }
      }
      const harness = item?.model ?? null;
      await ChatPanel.open({
        sessionId,
        harness,
        title: sessionLabel({ title: item?.title, model: harness }),
        preserveFocus: background,
      });
    })().finally(() => opening.delete(sessionId));
    opening.set(sessionId, run);
    return run;
  };

  const chatTabsTitled = (title: string): vscode.Tab[] =>
    vscode.window.tabGroups.all.flatMap((g) => g.tabs).filter((t) => isChatTab(t) && t.label === tabTitle(title));

  // 창을 열 때 고정된 세션의 탭을 연다(spec/02 2.2절). VS Code가 되살린 탭은 보이기 전에는 웹뷰가 서지 않는다. 그런 탭은 자리를
  // 그대로 두고 세션에만 먼저 붙는다. 어느 세션의 탭인지는 제목으로만 알 수 있다.
  const showPinned = async (item: SessionListItem): Promise<void> => {
    if (getActivePanel(item.sessionId)) return;
    if (chatTabsTitled(sessionLabel(item)).length > 0) hub.hold(item);
    else await showSession(item.sessionId, true, item);
  };
  let pinnedShown = false;
  const showAllPinned = async (items: SessionListItem[]): Promise<void> => {
    if (pinnedShown) return;
    pinnedShown = true;
    const pinned = items.filter((i) => i.pinnedAt).sort((a, b) => a.pinnedAt!.localeCompare(b.pinnedAt!));
    for (const item of pinned) await showPinned(item);
  };
  // 아직 보지 않은 탭을 닫으면 패널이 없어 닫힘이 오지 않는다. 고정된 세션이면 다시 연다. 다른 칸으로 옮길 때도 닫힘이 먼저 오므로
  // 잠깐 뒤에 본다.
  const reopenHeld = async (): Promise<void> => {
    await new Promise((r) => setTimeout(r, 300));
    for (const item of await listSessions().catch(() => [])) if (item.pinnedAt && hub.get(item.sessionId)?.held) await showPinned(item);
  };

  // 새 세션을 띄울 폴더: 이 창의 폴더, 폴더 없는 창이면 '폴더 없음' 워크스페이스(spec/02 2.9절). 그 폴더는 core가 붙을 때
  // 알려 주므로 아직 붙지 않았으면 붙기를 기다린다.
  const sessionFolder = async (): Promise<string | undefined> => {
    const folder = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath ?? api.workspace()?.path;
    if (folder) return folder;
    return new Promise((resolve) => {
      const sub = api.onConnected((info) => {
        sub.dispose();
        resolve(info.workspaces[0]?.path);
      });
    });
  };

  const startNew = async (harness: Harness): Promise<void> => {
    const folder = await sessionFolder();
    if (!folder) {
      void vscode.window.showWarningMessage(vscode.l10n.t('Ergane: No folder is open.'));
      return;
    }
    output.log(`New session [${harness}]: cwd=${folder}`);
    await ChatPanel.open({ harness, title: cliDisplayName(harness), preserveFocus: false, createIn: folder });
  };

  if (takeOldTabs) {
    const shown = vscode.window.tabGroups.all.flatMap(({ activeTab: t }) =>
      t?.input instanceof vscode.TabInputWebview && t.input.viewType.endsWith(OLD_CHAT_VIEW) ? [t] : [],
    );
    const sub = api.onConnected(() => {
      sub.dispose();
      // 이어받는 중인 탭이 자리를 잡기를 기다린다.
      setTimeout(() => void ChatPanel.closeDeadOldTabs(shown), 1000);
    });
    context.subscriptions.push(sub);
  }

  context.subscriptions.push(
    // 아직 보지 않은 탭은 닫을 패널이 없어 VS Code의 탭을 닫는다. 제목이 같은 탭이 또 있으면 어느 것인지 몰라 둔다.
    api.on('session.exit', (p) => {
      const tab = hub.get(p.sessionId);
      const found = tab?.held ? chatTabsTitled(tab.title) : [];
      if (found.length === 1) void vscode.window.tabGroups.close(found, true);
    }),
    ...hub.wire({
      reveal: (sessionId) => void showSession(sessionId, false),
      openTab: (sessionId) => void showSession(sessionId, true),
      listed: (items) => {
        void syncIsolatedTrees(items);
        void showAllPinned(items);
      },
    }),
    vscode.window.tabGroups.onDidChangeTabs((e) => {
      if (e.closed.length > 0 && hub.all().some((t) => t.held)) void reopenHeld();
      const closedChats = e.closed.filter(isChatTab);
      if (closedChats.length > 0) ChatPanel.onChatTabsClosed(closedChats, hub);
    }),

    vscode.commands.registerCommand('ergane.newSession', async () => {
      const picked = await vscode.window.showQuickPick<ModelChoice>(MODEL_CHOICES, {
        placeHolder: vscode.l10n.t('Select a harness to start'),
      });
      if (picked) await startNew(picked.model);
    }),

    // 탭 머리 아이콘의 고르기 창은 모델 목록 아래에 '보드 열기'를 둔다. 왼쪽 목록 머리에는 보드 열기
    // 단추가 따로 있어 ＋의 창(ergane.newSession)에는 넣지 않는다.
    vscode.commands.registerCommand('ergane.newSessionFromTab', async () => {
      const openBoard: vscode.QuickPickItem = {
        label: vscode.l10n.t('Open board'),
        iconPath: {
          light: vscode.Uri.joinPath(context.extensionUri, 'apps/extension/media/board-light.svg'),
          dark: vscode.Uri.joinPath(context.extensionUri, 'apps/extension/media/board-dark.svg'),
        },
      };
      const picked = await vscode.window.showQuickPick<ModelChoice | vscode.QuickPickItem>(
        [...MODEL_CHOICES, { label: '', kind: vscode.QuickPickItemKind.Separator }, openBoard],
        { placeHolder: vscode.l10n.t('Select a harness to start') },
      );
      if (!picked) return;
      if (picked === openBoard) {
        void vscode.commands.executeCommand('ergane.openBoard');
        return;
      }
      await startNew((picked as ModelChoice).model);
    }),

    // 탭 머리의 모델 고르기 창이 부르는 내부 명령(매니페스트에 없다).
    vscode.commands.registerCommand('ergane.newSessionWithModel', async (model: Harness) => {
      if (HARNESSES.includes(model)) await startNew(model);
    }),

    // 인자는 `{ sessionId }`면 된다. 세션 목록 줄(SessionListItem)을 그대로 넘겨도 된다.
    vscode.commands.registerCommand('ergane.openSession', async (arg?: Partial<SessionListItem>) => {
      if (!arg?.sessionId) return;
      await showSession(arg.sessionId, false, arg);
    }),

    vscode.commands.registerCommand('ergane.selectSession', async () => {
      let sessions: SessionListItem[];
      try {
        sessions = await listSessions();
      } catch (e) {
        output.warn(`세션 목록을 받지 못했다: ${errorText(e)}`);
        return;
      }
      if (sessions.length === 0) {
        void vscode.window.showInformationMessage(vscode.l10n.t('No sessions yet. Create one first.'));
        return;
      }
      interface SessionChoice extends vscode.QuickPickItem {
        session: SessionListItem;
      }
      const items: SessionChoice[] = sessions.map((s) => ({
        label: sessionLabel(s),
        description: `${s.model ? cliDisplayName(s.model) : vscode.l10n.t('Terminal')} · ${s.running ? vscode.l10n.t('Running') : timeAgo(s.lastChattedAt ?? s.createdAt)}`,
        session: s,
      }));
      const picked = await vscode.window.showQuickPick(items, { placeHolder: vscode.l10n.t('Select a session') });
      if (picked) await showSession(picked.session.sessionId, false, picked.session);
    }),

    // 창을 다시 열 때 열려 있던 탭을 되살린다. 웹뷰가 서면 session.open으로 붙는다 — 살아 있으면 다시 붙고,
    // 끝났으면 core가 이어 연다(spec/03 7.4절). 그 사이 지워진 세션은 not-found로 탭을 닫는다.
    ...chatViews.map((view) =>
      vscode.window.registerWebviewPanelSerializer(view, {
        async deserializeWebviewPanel(panel: vscode.WebviewPanel, raw: unknown): Promise<void> {
          const state = parseRestoreState(raw);
          if (!state || getActivePanel(state.sessionId)) {
            panel.dispose();
            return;
          }
          ChatPanel.revive(panel, state);
        },
      }),
    ),
  );
}
