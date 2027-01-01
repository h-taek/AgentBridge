// 세션·터미널 탭의 xterm(계획 4.3절). 그리기 규칙(쓰기 줄, PTY 크기로 그리기, 입력 규칙)은 packages/ui/src/terminal이다.
//   - WebGL은 보이는 터미널에만 붙이고, 가려지면 떼어 버린다(dispose). 다시 보이면 새로 붙인다 — 장치를 잃은 터미널도 같다.
//     장치를 잃으면 그 애드온을 버리고 기본(DOM) 그리기로 돌아간다(research 04 7절).
//   - 글꼴·줄 높이는 익스텐션 터미널과 같다(Menlo 계열, 1.2). TUI는 상자 선·화면 배치가 줄 높이에 맞춰 그려져 줄 간격을 넓히면
//     선이 끊기고 화면이 벌어진다. 바탕은 비워 창 흐림이 보이게 한다.
import { FitAddon } from '@xterm/addon-fit';
import { Unicode11Addon } from '@xterm/addon-unicode11';
import { WebglAddon } from '@xterm/addon-webgl';
import { Terminal } from '@xterm/xterm';
import '@xterm/xterm/css/xterm.css';
import { hostOs, keys } from '@ergane/ui/platform';
import type { Platform } from '@ergane/ui/protocol';
import { attachInputRules, attachWindowsClipboard, createTermQueue, layoutToPty, SHIFT_ENTER, xtermPtyOptions, type Size } from '@ergane/ui/terminal';
import type { Screen } from './controller';
import { parkWebgl, unparkWebgl } from './webglPool';

/** 사용자 이벤트 뒤 이 시간 안의 onData는 사용자 입력이다. */
const USER_WINDOW_MS = 100;

// VS Code Dark Modern 터미널 색(익스텐션 웹뷰의 기본값과 같다).
// 바탕은 투명이되 색은 실제로 보이는 바탕(창 바탕 위 카드 바탕, 화면에서 잰 #171717)이다. 투명도만 0이어야 하는 까닭:
//   - WebGL은 꾸밈(흐림·기울임 등)이 붙은 칸의 바탕을 테마 바탕색으로 따로 칠하면서 투명도를 버린다(불투명). 색이 검정이면
//     codex 글자 뒤가 검게 칠해진다.
//   - 바탕색 질문(OSC 11)에 xterm이 이 색으로 답한다. 검정으로 답하면 그 답으로 색을 정하는 TUI의 화면이 어긋난다.
const THEME = {
  background: 'rgba(23,23,23,0)',
  // 기본 글자색은 앱의 --fg(theme.css)와 같은 값이다.
  foreground: '#dadada',
  cursor: '#dadada',
  cursorAccent: '#1e1e1e',
  selectionBackground: '#264f78',
  black: '#000000',
  red: '#cd3131',
  green: '#0dbc79',
  yellow: '#e5e510',
  blue: '#2472c8',
  magenta: '#bc3fbc',
  cyan: '#11a8cd',
  white: '#e5e5e5',
  brightBlack: '#666666',
  brightRed: '#f14c4c',
  brightGreen: '#23d18b',
  brightYellow: '#f5f543',
  brightBlue: '#3b8eea',
  brightMagenta: '#d670d6',
  brightCyan: '#29b8db',
  brightWhite: '#ffffff',
};

export interface TermView extends Screen {
  setPtyPlatform(platform: Platform): void;
  /** 기본 글자 크기를 바꾼다(앱 설정). 열린 터미널은 바로 그 크기로 다시 맞춘다. */
  /** 글꼴을 바꾸고 칸 크기를 다시 잰다. */
  setFontFamily(family: string): void;
  setFontSize(size: number): void;
  /** 줄 높이를 바꾸고 창 크기를 다시 잰다. */
  setLineHeight(lineHeight: number): void;
  /** 기본 글자 크기로 들어가는 창 크기를 재고 PTY 크기로 다시 맞춘다. 가려져 잴 수 없으면 null. */
  measure(): Size | null;
  /** WebGL을 붙이거나 뗀다. */
  setWebgl(on: boolean): void;
  /** 가려졌다. 다시 볼 때 빨리 그리게 WebGL을 남겨 두되, 가려진 터미널이 많으면 오래된 것부터 뗀다(webglPool.ts). */
  parkWebgl(): void;
  /** 자리(el)가 다른 창으로 옮겨졌다. */
  moved(): void;
  focus(): void;
  /** 터미널의 내용 전체를 고른다. */
  selectAll(): void;
  dispose(): void;
}

export interface TermOptions {
  ptyPlatform?: Platform;
  /** 고정폭 글꼴 목록(앱 설정 font, ui/monoFont.ts monoFamily). */
  fontFamily: string;
  fontSize: number;
  /** 줄 높이(글자 크기의 배수, 앱 설정 terminal.lineHeight). */
  lineHeight: number;
  /** 사용자 입력(입력 규칙을 거친 것). */
  onInput(data: string): void;
  /** 터미널 응답(커서 위치 응답 등 — 사용자 이벤트 없이 xterm이 낸 onData). */
  onReply(data: string): void;
  /** 사용자가 키를 눌렀다(xterm에 넘기는 키). */
  onKey(): void;
  /** 터미널이 키보드 초점을 얻었다. */
  onFocus(): void;
  onBlur(): void;
  /** 쓰기가 실패해 그린 화면을 믿을 수 없다. 새 snapshot이 필요하다. */
  onRedraw(): void;
}

const INVERSE = 0x4000000; // xterm FgFlags.INVERSE
const BG_COLOR_MODE = 0x3000000; // xterm Attributes.CM_MASK (0 = 기본 바탕)
const PATCHED = Symbol('ergane.webglDefaultBg');

/** 한글 자모·음절이 든 입력(xterm에 맡기지 않고 직접 보낼 한글 입력을 가린다). */
const HANGUL = /\p{Script=Hangul}/u;

/** insertReplacementText가 지운 글자 수: 바꾸기 앞 값 + 새 글자 - 바꾼 뒤 값(입력칸 끝에서 바꾼다). */
export function replacedCount(before: string, after: string, data: string): number {
  return [...before].length + [...data].length - [...after].length;
}

/**
 * xterm WebGL은 흐림·기울임 표시를 바탕 값(bg)에 함께 담아, 그 칸의 바탕이 기본색이어도 '바탕 있음'으로 보고 테마 바탕색
 * 사각형을 불투명(알파 1)으로 칠한다. 창이 반투명이면 굵은·흐린 글자(codex 등) 뒤가 얼룩진다. 바탕이 기본색이고 뒤집기가
 * 아닌 사각형은 테마 바탕의 투명도를 쓰게 고친다. 내부 구조(_renderer._rectangleRenderer)를 못 찾으면 손대지 않는다.
 */
export function patchWebglBackgrounds(addon: unknown): boolean {
  type Rect = { _updateRectangle: (v: { attributes: Float32Array }, at: number, fg: number, bg: number, ...rest: number[]) => void };
  const rr = (addon as { _renderer?: { _rectangleRenderer?: { value?: Rect } } })?._renderer?._rectangleRenderer?.value;
  const proto = rr ? (Object.getPrototypeOf(rr) as Rect & { [PATCHED]?: true }) : null;
  if (!proto || typeof proto._updateRectangle !== 'function') return false;
  if (proto[PATCHED]) return true;
  const original = proto._updateRectangle;
  proto._updateRectangle = function (this: Rect & { _themeService?: { colors: { background: { rgba: number } } } }, v, at, fg, bg, ...rest) {
    original.call(this, v, at, fg, bg, ...rest);
    if (!(fg & INVERSE) && (bg & BG_COLOR_MODE) === 0) {
      const rgba = this._themeService?.colors.background.rgba ?? 0;
      v.attributes[at + 7] = (rgba & 0xff) / 255;
    }
  };
  proto[PATCHED] = true;
  return true;
}

/**
 * 마우스 모드에서 xterm은 누를 때마다 문서에 뗌 · 끌기 듣개를 새로 걸고 뗄 때 푼다. 뗌이 오지 않은 누름(macOS 우클릭 메뉴가 뗌을
 * 가져간다) 뒤에 다시 누르면 같은 함수라 새로 걸리지 않은 채 옛것만 풀려, 그 뒤로 뗌과 끌기가 CLI에 가지 않는다(xterm.js #6315,
 * 6.1.0-beta.340). 상류 수정(#6316)처럼 누르기 전에 남은 듣개를 먼저 푼다. 이 수정이 든 xterm으로 올리면 지운다.
 */
function patchMouseRelease(term: Terminal): void {
  type Listener = { clear(): void } | undefined;
  type Down = (ctx: { mouseupListener: Listener; mousedragListener: Listener }, ev: MouseEvent) => void;
  const mouse = (term as unknown as { _core?: { _mouseService?: { _handleMouseDown?: Down } } })._core?._mouseService;
  const original = mouse?._handleMouseDown;
  if (!mouse || !original) return;
  mouse._handleMouseDown = function (ctx, ev) {
    ctx.mouseupListener?.clear();
    ctx.mousedragListener?.clear();
    original.call(this, ctx, ev);
  };
}

export function createTerm(el: HTMLElement, o: TermOptions): TermView {
  const term = new Terminal({
    ...xtermPtyOptions(o.ptyPlatform),
    fontFamily: o.fontFamily,
    fontSize: o.fontSize,
    lineHeight: o.lineHeight,
    theme: THEME,
    allowTransparency: true,
    cursorBlink: true,
    allowProposedApi: true,
    drawBoldTextInBrightColors: true,
    scrollbar: { showScrollbar: false },
    // 새 창에서 처음 만들어도 요소는 메인 문서의 것이다. 새 창의 문서가 만든 요소는 메인 창으로 옮기면 `instanceof`로 알아보지 못한다.
    documentOverride: document,
  });
  const unicode11 = new Unicode11Addon();
  term.loadAddon(unicode11);
  term.unicode.activeVersion = '11';
  const fit = new FitAddon();
  term.loadAddon(fit);
  term.open(el);
  const clipboard = hostOs === 'windows' ? attachWindowsClipboard(term) : null;
  patchMouseRelease(term);

  let pty: Size | null = null;
  // 이 화면이 크기 주인이다(받은 PTY 크기가 이 화면이 알린 크기). 창이 바뀌면 창 크기로 바로 그린다.
  let owned = false;
  // 기본 글자 크기. 앱 설정이 바뀌면 setFontSize가 바꾼다(열린 터미널도 따라간다).
  let base = o.fontSize;
  const relayout = () => layoutToPty(term, fit, base, pty, owned);
  const queue = createTermQueue(term, o.onRedraw);

  // xterm onData는 사용자 입력과 터미널 응답(커서 위치 응답 등)을 함께 낸다. 출처는 xterm 내부 신호로 가른다: coreService가
  // 사용자 입력일 때만 onData 바로 앞에 onUserInput을 낸다(xterm 자신도 이 신호로 선택 해제·스크롤 내리기를 한다). 공개 API가
  // 아니라 xterm을 올릴 때 깨질 수 있어, 신호가 없으면 사용자 이벤트(키·입력·조합 확정·붙여넣기·마우스) 직후 USER_WINDOW_MS
  // 안에 온 것을 사용자 입력으로 보는 옛 방식으로 돌아간다(시험이 이 신호가 있음을 지킨다).
  // Shift+Enter는 입력 규칙이 미뤄 낼 수 있어 늘 사용자 입력이다.
  let userUntil = -Infinity;
  const markUser = () => {
    userUntil = performance.now() + USER_WINDOW_MS;
  };
  const core = (term as unknown as { _core?: { coreService?: { onUserInput?: (fn: () => void) => { dispose(): void } } } })._core?.coreService;
  const source = typeof core?.onUserInput === 'function';
  let userInput = false;
  const userSignal = source ? core!.onUserInput!(() => (userInput = true)) : null;
  const send = (d: string) =>
    d === SHIFT_ENTER || (source ? userInput : performance.now() <= userUntil) ? o.onInput(d) : o.onReply(d);
  // 화면의 단축키가 먼저 처리한 키(capture에서 preventDefault)는 xterm에 넘기지 않는다. xterm에 넘기는 키는 xterm이 처리하기
  // 전에 알린다(그 키의 입력보다 session.focus가 먼저 나가게).
  const detachInput = attachInputRules(term, send, (e) => {
    if (e.defaultPrevented) return false;
    markUser();
    if (e.type === 'keydown' && !e.metaKey) o.onKey();
    if (hostOs === 'windows' && e.type === 'keydown' && keys.matches('Ctrl+Backspace', e)) {
      e.preventDefault();
      term.input('\x17', true);
      return false;
    }
    return clipboard?.onKey(e) ?? true;
  });
  // 입력 규칙의 onData 처리가 끝난 뒤(등록 순서) 이 데이터의 출처 표시를 지운다.
  const userDone = source ? term.onData(() => (userInput = false)) : null;
  const textarea = term.textarea;
  textarea?.addEventListener('focus', o.onFocus);
  textarea?.addEventListener('blur', o.onBlur);
  const userEvents: [EventTarget | undefined, string][] = [
    [textarea, 'input'],
    [textarea, 'compositionend'],
    [textarea, 'paste'],
    [el, 'mousedown'],
    [el, 'mouseup'],
    [el, 'wheel'],
  ];
  for (const [target, type] of userEvents) target?.addEventListener(type, markUser, true);

  // macOS 웹뷰(WKWebView)는 한글 조합에 composition 이벤트를 내지 않을 때가 있다. 그때는 키를 누르기 전에 첫 자모를 insertText로
  // 넣고, 조합이 바뀔 때마다 그 글자를 insertReplacementText로 바꾼다(ㄱ → 가 → 간). xterm은 바꾸기를 버리고, insertText도 앞 키를
  // 아직 떼지 않았으면(빨리 칠 때) 키 처리에서 보냈다고 여겨 버린다. 그래서 한글 입력은 xterm보다 먼저(감싼 요소의 capture) 받아
  // 직접 보낸다: 넣기는 그 글자를, 바꾸기는 바뀐 글자 수만큼 지우기(DEL) 뒤 새 글자를. 조합 이벤트가 오는 경우는 아래에서 받는다.
  let beforeReplace = '';
  const onBeforeInput = (e: Event) => {
    if ((e as InputEvent).inputType === 'insertReplacementText') beforeReplace = textarea?.value ?? '';
  };
  const onHangul = (e: Event) => {
    const ev = e as InputEvent;
    if (ev.target !== textarea || ev.isComposing || !ev.data || !HANGUL.test(ev.data)) return;
    let data: string;
    if (ev.inputType === 'insertText') data = ev.data;
    else if (ev.inputType === 'insertReplacementText') data = '\x7f'.repeat(Math.max(0, replacedCount(beforeReplace, textarea.value, ev.data))) + ev.data;
    else return;
    ev.stopPropagation();
    markUser();
    term.input(data, true);
  };

  // 같은 macOS 웹뷰가 한글에 조합 이벤트를 낼 때도 있다. 그때도 위와 같은 길로 보낸다: 조합이 바뀔 때마다 앞서 보낸 조합 글자와 다른
  // 끝부분만 지우고(DEL) 새로 쓴다. xterm의 조합 상자(검은 바탕, 커서 칸을 다 덮지 못한다)는 쓰지 않는다 — compositionupdate를
  // 막아 상자를 비워 두고, 조합이 끝날 때 숨은 입력칸을 비워 xterm이 확정 글자를 다시 보내지 않게 한다. compositionstart는 xterm에
  // 넘긴다: xterm이 조합 중으로 알아야 그 사이의 키(229)를 입력칸 변화로 보내지 않는다. 한글이 아닌 조합(일본어 등)은 xterm에 맡긴다.
  let composed: string | null = null; // 이 조합에서 보낸 글자. null이면 이 조합은 xterm 몫이다
  const syncComposition = (next: string) => {
    const prev = [...composed!];
    const cur = [...next];
    let same = 0;
    while (same < prev.length && same < cur.length && prev[same] === cur[same]) same++;
    const data = '\x7f'.repeat(prev.length - same) + cur.slice(same).join('');
    composed = next;
    if (!data) return;
    markUser();
    term.input(data, true);
  };
  const onCompositionStart = (e: Event) => {
    if (e.target === textarea) composed = null;
  };
  const onCompositionUpdate = (e: Event) => {
    const ev = e as CompositionEvent;
    if (ev.target !== textarea || (composed === null && !HANGUL.test(ev.data ?? ''))) return;
    composed ??= '';
    ev.stopPropagation();
    syncComposition(ev.data ?? '');
  };
  const onCompositionEnd = (e: Event) => {
    const ev = e as CompositionEvent;
    if (ev.target !== textarea || composed === null) return;
    if (ev.data) syncComposition(ev.data);
    composed = null;
    textarea.value = '';
  };
  if (hostOs === 'macos') {
    el.addEventListener('beforeinput', onBeforeInput, true);
    el.addEventListener('input', onHangul, true);
    el.addEventListener('compositionstart', onCompositionStart, true);
    el.addEventListener('compositionupdate', onCompositionUpdate, true);
    el.addEventListener('compositionend', onCompositionEnd, true);
  }

  let webgl: WebglAddon | null = null;
  // 이 표시 구간에서 WebGL을 붙이지 못했거나 장치를 잃었다. 가려졌다 다시 보일 때까지 다시 붙이지 않는다.
  let webglBlocked = false;
  let parked = false;
  const dropWebgl = () => {
    const a = webgl;
    webgl = null;
    unparkWebgl(dropWebgl);
    a?.dispose();
  };

  return {
    snapshot(bytes, cols, rows, applied, own) {
      // reset·크기 맞추기·쓰기를 한 작업으로: 다 성공했을 때만 applied, 실패하면 쓰기 줄이 다시 그리기를 청한다(onRedraw).
      queue.snapshot(
        () => {
          term.reset();
          pty = { cols, rows };
          owned = own;
          relayout();
        },
        bytes,
        applied,
      );
    },
    output(bytes, drawn) {
      queue.write(bytes, drawn);
    },
    text(line) {
      queue.write(`\r\n${line}\r\n`);
    },
    ptySize(cols, rows, own) {
      queue.sync(() => {
        pty = { cols, rows };
        owned = own;
        relayout();
      });
    },
    measure: relayout,
    setPtyPlatform(platform) {
      const { windowsPty } = xtermPtyOptions(platform);
      if (windowsPty && term.options.windowsPty?.buildNumber !== windowsPty.buildNumber) term.options.windowsPty = windowsPty;
    },
    setFontSize(size) {
      if (base === size) return;
      base = size;
      relayout();
    },
    setFontFamily(family) {
      if (term.options.fontFamily === family) return;
      term.options.fontFamily = family;
      relayout();
    },
    setLineHeight(lh) {
      if (term.options.lineHeight === lh) return;
      term.options.lineHeight = lh;
      relayout();
    },
    setWebgl(on) {
      parked = false;
      if (!on) {
        webglBlocked = false;
        dropWebgl();
        return;
      }
      unparkWebgl(dropWebgl);
      if (webgl || webglBlocked) return;
      let a: WebglAddon | null = null;
      try {
        a = new WebglAddon();
        const addon = a;
        addon.onContextLoss(() => {
          // 가려진 동안 잃었으면 다시 볼 때 새로 붙인다.
          webglBlocked = !parked;
          if (webgl === addon) dropWebgl();
          else addon.dispose();
        });
        term.loadAddon(addon);
        patchWebglBackgrounds(addon);
        webgl = addon;
      } catch {
        // WebGL을 못 쓰면 이 표시 구간은 기본 그리기로 둔다.
        webglBlocked = true;
        try {
          a?.dispose();
        } catch {
          // 반쯤 붙은 애드온의 해제 실패는 무시한다.
        }
      }
    },
    moved() {
      // xterm이 새 창의 타이머 · 화면 갱신 · 보임 감시로 바꿔 건다. 내용과 WebGL은 그대로다(새로 만들면 글자 굵기가 달라진다).
      term.open(el);
    },
    focus() {
      term.focus();
    },
    selectAll() {
      term.selectAll();
    },
    parkWebgl() {
      parked = true;
      webglBlocked = false;
      if (webgl) parkWebgl(dropWebgl);
    },
    dispose() {
      textarea?.removeEventListener('focus', o.onFocus);
      textarea?.removeEventListener('blur', o.onBlur);
      for (const [target, type] of userEvents) target?.removeEventListener(type, markUser, true);
      el.removeEventListener('beforeinput', onBeforeInput, true);
      el.removeEventListener('input', onHangul, true);
      el.removeEventListener('compositionstart', onCompositionStart, true);
      el.removeEventListener('compositionupdate', onCompositionUpdate, true);
      el.removeEventListener('compositionend', onCompositionEnd, true);
      clipboard?.dispose();
      detachInput();
      userSignal?.dispose();
      userDone?.dispose();
      dropWebgl();
      term.dispose();
    },
  };
}
