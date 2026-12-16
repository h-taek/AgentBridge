// 터미널 입력 규칙(익스텐션 세션 탭과 데스크톱 세션·터미널 탭이 함께 쓴다, spec/03 13.1절).
//   - Shift+Enter는 줄바꿈 입력(Option+Enter와 같은 `ESC CR`)이다.
//   - 한글 조합 중 Shift+Enter는 바로 보내지 않고 조합한 글자가 PTY로 나간 직후에 보낸다(조합 글자가 다음 줄로 밀리지 않게).
//     조합 확정이 오지 않으면 200ms 뒤에 보낸다. IME가 한 번 누른 키에 keydown을 두 번 내므로 50ms 안의 두 번째는 버린다.
// 원본 AgentBridge(02_AgentBridge_App XtermView.tsx)에서 익스텐션으로 옮긴 상태 머신을 그대로 옮겼다.

export const SHIFT_ENTER = '\x1b\r';
export const SHIFT_ENTER_LOCK_MS = 50;
export const SHIFT_ENTER_FALLBACK_MS = 200;

export interface InputClock {
  now(): number;
  setTimeout(fn: () => void, ms: number): unknown;
  clearTimeout(handle: unknown): void;
}

const realClock: InputClock = {
  now: () => performance.now(),
  setTimeout: (fn, ms) => setTimeout(fn, ms),
  clearTimeout: (h) => clearTimeout(h as ReturnType<typeof setTimeout>),
};

/** 키 이벤트에서 이 규칙이 읽는 부분. */
export type InputKeyEvent = Pick<KeyboardEvent, 'type' | 'key' | 'shiftKey' | 'preventDefault'>;

export interface InputRules {
  /** xterm onData. 받은 입력을 보내고, 조합 중 미뤄 둔 Shift+Enter가 있으면 그 뒤에 보낸다. */
  onData(data: string): void;
  /** xterm attachCustomKeyEventHandler에 넣는다. false면 xterm이 그 키를 처리하지 않는다. */
  onKey(e: InputKeyEvent): boolean;
  compositionStart(): void;
  compositionEnd(): void;
  /** 미뤄 둔 Shift+Enter를 버린다. */
  dispose(): void;
}

export function createInputRules(send: (data: string) => void, clock: InputClock = realClock): InputRules {
  let composing = false;
  let pendingShiftEnter = false;
  let lastShiftEnterAt = -Infinity;
  let fallback: unknown = null;

  const emitShiftEnter = () => {
    if (fallback !== null) {
      clock.clearTimeout(fallback);
      fallback = null;
    }
    pendingShiftEnter = false;
    send(SHIFT_ENTER);
  };

  return {
    onData(data) {
      send(data);
      // 조합 확정된 글자가 PTY로 나간 직후 미뤄 둔 줄바꿈을 보낸다.
      if (pendingShiftEnter) emitShiftEnter();
    },
    onKey(e) {
      if (e.type !== 'keydown' || e.key !== 'Enter' || !e.shiftKey) return true;
      e.preventDefault();
      const now = clock.now();
      // IME가 한 번의 입력에 keydown을 두 번 낸다 — 50ms 안 두 번째는 버린다.
      if (now - lastShiftEnterAt < SHIFT_ENTER_LOCK_MS) return false;
      lastShiftEnterAt = now;
      if (composing) {
        pendingShiftEnter = true;
        fallback = clock.setTimeout(() => {
          fallback = null;
          if (pendingShiftEnter) emitShiftEnter();
        }, SHIFT_ENTER_FALLBACK_MS);
      } else {
        emitShiftEnter();
      }
      return false;
    },
    compositionStart() {
      composing = true;
    },
    compositionEnd() {
      composing = false;
    },
    dispose() {
      if (fallback !== null) clock.clearTimeout(fallback);
      fallback = null;
      pendingShiftEnter = false;
    },
  };
}

/** xterm Terminal에서 이 규칙이 쓰는 부분. */
export interface InputTerminal {
  readonly textarea: HTMLTextAreaElement | undefined;
  onData(fn: (data: string) => void): { dispose(): void };
  attachCustomKeyEventHandler(fn: (e: KeyboardEvent) => boolean): void;
}

/**
 * 연 xterm(term.open 뒤)에 입력 규칙을 건다. `keyFilter`가 false를 돌려주는 키는 xterm에 넘기지 않는다(화면의 단축키가 먼저
 * 처리한 키 등). 돌려받은 함수로 뗀다.
 */
export function attachInputRules(
  term: InputTerminal,
  send: (data: string) => void,
  keyFilter?: (e: KeyboardEvent) => boolean,
): () => void {
  const rules = createInputRules(send);
  const data = term.onData((d) => rules.onData(d));
  const textarea = term.textarea;
  const start = () => rules.compositionStart();
  const end = () => rules.compositionEnd();
  textarea?.addEventListener('compositionstart', start);
  textarea?.addEventListener('compositionend', end);
  term.attachCustomKeyEventHandler((e) => (keyFilter && !keyFilter(e) ? false : rules.onKey(e)));
  return () => {
    data.dispose();
    textarea?.removeEventListener('compositionstart', start);
    textarea?.removeEventListener('compositionend', end);
    rules.dispose();
  };
}
