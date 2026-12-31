// 세션 탭 xterm 감싸기(계획 4.3절): 키 순서와 WebGL 붙이고 떼기. xterm과 애드온은 가짜다.
import { beforeEach, describe, expect, it, vi } from 'vitest';

const h = vi.hoisted(() => ({
  keyHandler: null as ((e: KeyboardEvent) => boolean) | null,
  onData: null as ((d: string) => void) | null,
  failWebgl: false,
  webgls: [] as { disposed: number; lose: () => void }[],
  term: null as null | { options: Record<string, unknown> },
  /** 참이면 가짜 xterm이 coreService.onUserInput을 낸다. */
  withUserSignal: false,
  userInput: null as (() => void) | null,
  dataHandlers: [] as ((d: string) => void)[],
}));

vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    options: Record<string, unknown> = {};
    _core: unknown;
    constructor() {
      h.term = this;
      h.dataHandlers = [];
      if (h.withUserSignal) {
        this._core = {
          coreService: {
            onUserInput(fn: () => void) {
              h.userInput = fn;
              return { dispose() {} };
            },
          },
        };
      }
    }
    cols = 80;
    rows = 24;
    unicode = { activeVersion: '' };
    textarea = document.createElement('textarea');
    loadAddon(a: { load?: () => void }) {
      a.load?.();
    }
    open() {}
    onData(fn: (d: string) => void) {
      h.dataHandlers.push(fn);
      h.onData = (d) => h.dataHandlers.forEach((f) => f(d));
      return { dispose() {} };
    }
    attachCustomKeyEventHandler(fn: (e: KeyboardEvent) => boolean) {
      h.keyHandler = fn;
    }
    reset() {}
    write(_d: unknown, cb?: () => void) {
      cb?.();
    }
    resize() {}
    focus() {}
    input(d: string) {
      h.onData?.(d);
    }
    dispose() {}
  },
}));
vi.mock('@xterm/addon-fit', () => ({ FitAddon: class { proposeDimensions() { return { cols: 80, rows: 24 }; } } }));
vi.mock('@xterm/addon-unicode11', () => ({ Unicode11Addon: class {} }));
vi.mock('@xterm/addon-webgl', () => ({
  WebglAddon: class {
    rec = { disposed: 0, lose: () => undefined as void };
    constructor() {
      h.webgls.push(this.rec);
    }
    load() {
      if (h.failWebgl) throw new Error('no webgl');
    }
    onContextLoss(fn: () => void) {
      this.rec.lose = fn;
    }
    dispose() {
      this.rec.disposed += 1;
    }
  },
}));

const { createTerm, patchWebglBackgrounds } = await import('./term');
const { KEEP_HIDDEN } = await import('./webglPool');

function make() {
  const keys: string[] = [];
  const sent: string[] = [];
  const view = createTerm(document.createElement('div'), {
    fontFamily: "Menlo",
    fontSize: 13,
    lineHeight: 1.1,
    onInput: (d) => void sent.push(`input ${d}`),
    onReply: (d) => void sent.push(`reply ${d}`),
    onKey: () => keys.push('key'),
    onFocus: () => undefined, onBlur: () => undefined,
    onRedraw: () => undefined,
  });
  return { view, keys, sent };
}

const key = (defaultPrevented: boolean) =>
  ({ type: 'keydown', key: 'a', shiftKey: false, metaKey: false, defaultPrevented, preventDefault() {} }) as unknown as KeyboardEvent;

describe('세션 탭 xterm', () => {
  beforeEach(() => {
    h.withUserSignal = false;
    h.failWebgl = false;
    h.webgls.length = 0;
  });

  // 잡는 결함: xterm이 처리한 키(preventDefault로 막음)를 뒤에서 보면 처리된 키로 착각해 초점 뒤 첫 키의 session.focus가 빠지거나,
  // 앱 단축키가 처리한 키가 xterm에 들어가 PTY에 글자로 나간다.
  it('xterm이 처리하기 전에 키를 알리고, 앱 단축키가 처리한 키는 xterm에 넘기지 않는다', () => {
    const { keys } = make();
    expect(h.keyHandler!(key(false))).toBe(true);
    expect(keys).toEqual(['key']);
    expect(h.keyHandler!(key(true))).toBe(false);
    expect(keys).toEqual(['key']);
  });

  // 잡는 결함: WebGL 붙이기가 실패하거나 장치를 잃은 뒤 같은 표시 구간에서 크기 바뀔 때마다 다시 붙여 장치가 쌓이고,
  // 실패한 애드온이 해제되지 않는다. 가려졌다 다시 보이면 새로 붙어야 한다.
  it('WebGL은 실패·장치 손실 뒤 그 표시 구간에서 다시 붙이지 않고, 실패한 애드온은 해제하며, 다시 보이면 새로 붙인다', () => {
    const { view } = make();
    h.failWebgl = true;
    view.setWebgl(true);
    view.setWebgl(true);
    expect(h.webgls.map((w) => w.disposed)).toEqual([1]);

    h.failWebgl = false;
    view.setWebgl(false);
    view.setWebgl(true);
    expect(h.webgls).toHaveLength(2);
    h.webgls[1].lose();
    view.setWebgl(true);
    expect(h.webgls).toHaveLength(2);
    expect(h.webgls[1].disposed).toBe(1);

    view.setWebgl(false);
    view.setWebgl(true);
    expect(h.webgls).toHaveLength(3);
  });

  // 잡는 결함: 탭을 옮길 때마다 WebGL을 버리고 새로 만들어 전환이 느리다. 반대로 모두 남기면 WebKit이 장치 한도를 넘겼다며 보이는
  // 터미널의 장치를 빼앗는다. 가려진 동안 잃은 장치는 다시 볼 때 새로 붙어야 한다.
  it('가려진 터미널은 최근 것만 WebGL을 남기고, 다시 보이면 남은 것을 그대로 쓴다', () => {
    const views = Array.from({ length: KEEP_HIDDEN + 1 }, () => make().view);
    for (const v of views) {
      v.setWebgl(true);
      v.parkWebgl();
    }
    expect(h.webgls.map((w) => w.disposed)).toEqual([1, ...Array<number>(KEEP_HIDDEN).fill(0)]);

    const made = h.webgls.length;
    views[1].setWebgl(true);
    expect(h.webgls).toHaveLength(made);
    views[0].setWebgl(true);
    expect(h.webgls).toHaveLength(made + 1);

    h.webgls[2].lose();
    views[2].setWebgl(true);
    expect(h.webgls).toHaveLength(made + 2);
    for (const v of views) v.dispose();
    expect(h.webgls.every((w) => w.disposed === 1)).toBe(true);
  });

  // 잡는 결함: xterm onData로 오는 터미널 응답(커서 위치 응답 등)을 사용자 입력과 같이 다뤄, focus가 크기를 기다리는 동안 응답까지
  // 묶이거나, 반대로 사용자 입력이 응답으로 분류돼 focus보다 먼저 나간다.
  it('사용자 이벤트 직후의 onData는 입력, 그 밖은 터미널 응답으로 넘긴다', () => {
    const now = vi.spyOn(performance, 'now').mockReturnValue(1000);
    const { sent } = make();
    h.keyHandler!(key(false));
    h.onData!('a');
    now.mockReturnValue(5000);
    h.onData!('\x1b[3;1R');
    h.onData!('\x1b\r');
    expect(sent).toEqual(['input a', 'reply \x1b[3;1R', 'input \x1b\r']);
    now.mockRestore();
  });

  // 잡는 결함: 시간 창으로 가르면 IME 확정이 늦거나(창 밖의 사용자 입력이 응답으로 분류) 키를 누른 채 응답이 섞여 오는 경우(창 안의
  // 응답이 사용자 입력으로 분류)에 틀린다. xterm이 사용자 입력이라고 알린 데이터만 입력이다.
  it('xterm이 사용자 입력이라고 알린 onData만 입력으로, 시간과 상관없이 나머지는 응답으로 넘긴다', () => {
    h.withUserSignal = true;
    const now = vi.spyOn(performance, 'now').mockReturnValue(1000);
    const { sent } = make();
    h.keyHandler!(key(false)); // 사용자 이벤트 직후라도
    h.onData!('\x1b[3;1R'); // xterm이 사용자 입력이라 알리지 않은 응답은 응답이다
    now.mockReturnValue(900000); // 시간이 한참 지나도
    h.userInput!(); // xterm이 사용자 입력이라 알리면
    h.onData!('가'); // 입력이다
    h.onData!('\x1b[0n'); // 표시는 한 번만 쓰인다
    h.userInput!();
    h.onData!('\x1b\r');
    expect(sent).toEqual(['reply \x1b[3;1R', 'input 가', 'reply \x1b[0n', 'input \x1b\r']);
    now.mockRestore();
  });

  // 잡는 결함: 앱 설정에서 글꼴 크기를 바꿔도 이미 열린 터미널이 옛 글꼴 크기로 남는다(VS Code는 즉시 반영한다).
  // 잡는 결함: macOS 웹뷰는 한글 조합을 insertText(첫 자모) + insertReplacementText(바뀐 글자)로 내는데, 바꾸기를 보내지 않아
  // '가나'가 'ㄱㄴ'으로 들어가거나, 빨리 칠 때(앞 키를 떼기 전) xterm이 insertText를 버려 글자가 빠진다. 한글 입력은 xterm에
  // 닿기 전에 받아 보내고(넣기는 그대로, 바꾸기는 지우기 뒤 새 글자), 영문 입력은 xterm에 맡긴다.
  it('sends web view Hangul input itself, before xterm can drop it, and leaves other input to xterm', () => {
    const el = document.createElement('div');
    const sent: string[] = [];
    const view = createTerm(el, {
      fontFamily: 'Menlo',
      fontSize: 13,
      lineHeight: 1.1,
      onInput: (d) => void sent.push(d),
      onReply: (d) => void sent.push(`reply ${d}`),
      onKey: () => undefined,
      onFocus: () => undefined, onBlur: () => undefined,
      onRedraw: () => undefined,
    });
    const ta = (h.term as unknown as { textarea: HTMLTextAreaElement }).textarea;
    el.appendChild(ta);
    let reachedXterm = 0;
    ta.addEventListener('input', () => reachedXterm++);
    const type = (inputType: string, data: string, from: string, to: string) => {
      ta.value = from;
      ta.dispatchEvent(new InputEvent('beforeinput', { inputType, data, bubbles: true }));
      ta.value = to;
      ta.dispatchEvent(new InputEvent('input', { inputType, data, bubbles: true }));
    };
    type('insertText', 'ㄱ', '', 'ㄱ');
    type('insertReplacementText', '가', 'ㄱ', '가');
    type('insertReplacementText', '간', '가', '간');
    type('insertReplacementText', '가', '간', '가');
    type('insertText', '나', '가', '가나');
    type('insertText', 'a', '가나', '가나a');
    expect(sent).toEqual(['ㄱ', '\x7f가', '\x7f간', '\x7f가', '나']);
    expect(reachedXterm).toBe(1);
    view.dispose();
  });

  // 잡는 결함: 같은 웹뷰가 한글에 조합 이벤트를 낼 때 xterm의 검은 조합 상자에 그려져 커서 칸이 삐져나오거나, 조합 끝에 xterm이
  // 숨은 입력칸의 확정 글자를 한 번 더 보내거나, 바뀐 조합 글자를 지우지 않고 덧붙인다. 한글이 아닌 조합은 xterm에 맡겨야 한다.
  it('sends Hangul composition itself as it changes, and leaves other compositions to xterm', () => {
    const el = document.createElement('div');
    const sent: string[] = [];
    const view = createTerm(el, {
      fontFamily: 'Menlo',
      fontSize: 13,
      lineHeight: 1.1,
      onInput: (d) => void sent.push(d),
      onReply: (d) => void sent.push(`reply ${d}`),
      onKey: () => undefined,
      onFocus: () => undefined, onBlur: () => undefined,
      onRedraw: () => undefined,
    });
    const ta = (h.term as unknown as { textarea: HTMLTextAreaElement }).textarea;
    el.appendChild(ta);
    const reachedXterm: string[] = [];
    for (const t of ['compositionstart', 'compositionupdate', 'compositionend']) ta.addEventListener(t, () => reachedXterm.push(t));
    const fire = (type: string, data: string) => ta.dispatchEvent(new CompositionEvent(type, { data, bubbles: true }));

    fire('compositionstart', '');
    for (const d of ['ㄱ', '가', '간', '가']) fire('compositionupdate', d);
    ta.value = '가';
    fire('compositionend', '가');
    expect(sent).toEqual(['ㄱ', '\x7f가', '\x7f간', '\x7f가']);
    expect(ta.value).toBe('');
    expect(reachedXterm).toEqual(['compositionstart', 'compositionend']);

    reachedXterm.length = 0;
    fire('compositionstart', '');
    fire('compositionupdate', 'か');
    fire('compositionend', 'か');
    expect(sent).toHaveLength(4);
    expect(reachedXterm).toEqual(['compositionstart', 'compositionupdate', 'compositionend']);
    view.dispose();
  });

  it('moves an open terminal to a new base font size', () => {
    const { view } = make();
    view.setFontSize(18);
    expect(h.term!.options.fontSize).toBe(18);
  });
});

describe('WebGL 기본 바탕 사각형', () => {
  // 잡는 결함: xterm WebGL이 흐림·기울임 칸(바탕은 기본색)의 바탕을 불투명한 테마 바탕색으로 칠해, 반투명 창에서 codex의 굵은·흐린
  // 글자 뒤가 얼룩진다. 직접 지정한 바탕색과 뒤집기 칸은 원래대로 불투명해야 한다.
  it('keeps the theme background transparency for default-colored backgrounds only', () => {
    class Rect {
      _themeService = { colors: { background: { rgba: 0x17171700 } } };
      _updateRectangle(v: { attributes: Float32Array }, at: number, _fg: number, _bg: number) {
        v.attributes[at + 7] = 1;
      }
    }
    const addon = { _renderer: { _rectangleRenderer: { value: new Rect() } } };
    expect(patchWebglBackgrounds(addon)).toBe(true);
    const rect = addon._renderer._rectangleRenderer.value;
    const v = { attributes: new Float32Array(8) };
    const DIM = 0x8000000;
    rect._updateRectangle(v, 0, 0, DIM); // 흐림 표시만 있는 기본 바탕
    expect(v.attributes[7]).toBe(0);
    rect._updateRectangle(v, 0, 0, 0x3000000 | 0x303030); // 직접 지정한 RGB 바탕
    expect(v.attributes[7]).toBe(1);
    rect._updateRectangle(v, 0, 0x4000000, DIM); // 뒤집기
    expect(v.attributes[7]).toBe(1);
    expect(patchWebglBackgrounds({})).toBe(false);
  });
});
