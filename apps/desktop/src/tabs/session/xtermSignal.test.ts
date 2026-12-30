// 진짜 xterm(가짜 아님)으로 보는 것: 우리가 기대는 내부 신호와, 내부를 고쳐 막은 결함.
//
// xterm 내부 신호 확인: 세션 탭은 `_core.coreService.onUserInput`으로 사용자 입력과 터미널 응답을 가른다(term.ts).
// xterm을 올려 이 신호가 사라지거나 뜻이 바뀌면 이 시험이 먼저 깨진다.
import { Terminal } from '@xterm/xterm';
import { describe, expect, it, vi } from 'vitest';
import { createTerm } from './term';

type Core = { onUserInput?: (fn: () => void) => unknown; triggerDataEvent?: (data: string, wasUserInput?: boolean) => void };

describe('xterm 사용자 입력 신호', () => {
  // 잡는 결함: xterm 업그레이드로 내부 신호가 사라지면 조용히 시간 창 방식으로 돌아가 IME·키 반복에서 응답이 오분류된다.
  it('fires onUserInput right before onData for user input and not for terminal replies', async () => {
    const term = new Terminal({ allowProposedApi: true });
    const core = (term as unknown as { _core?: { coreService?: Core } })._core?.coreService;
    expect(typeof core?.onUserInput).toBe('function');
    const events: string[] = [];
    core!.onUserInput!(() => events.push('user'));
    term.onData((d) => events.push(`data ${JSON.stringify(d)}`));
    core!.triggerDataEvent!('abc', true); // 사용자 입력(키·붙여넣기가 xterm 안에서 이 길로 나온다)
    await new Promise<void>((r) => term.write('\x1b[5n', r)); // 장치 상태 질의 — xterm이 응답한다
    term.dispose();
    expect(events).toEqual(['user', 'data "abc"', 'data "\\u001b[0n"']);
  });
});

describe('마우스 모드의 클릭', () => {
  // 잡는 결함: 뗌이 오지 않은 누름(macOS 우클릭 메뉴가 뗌을 가져간다)이 한 번 있으면 그 뒤 모든 클릭의 뗌이 CLI에 가지 않아 한 번
  // 클릭이 듣지 않는다(xterm.js #6315). xterm을 올려 보정이 걸리지 않게 되어도 깨진다.
  it('keeps reporting releases after a press whose release never arrived', async () => {
    vi.stubGlobal('matchMedia', () => ({ matches: false, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} }));
    // jsdom에는 캔버스가 없다. 글자 폭을 재는 부분만 채운다(없으면 xterm이 칸 크기를 몰라 마우스를 보고하지 않는다).
    const context = { measureText: () => ({ width: 8, fontBoundingBoxAscent: 10, fontBoundingBoxDescent: 2 }) };
    vi.stubGlobal('OffscreenCanvas', class { getContext = () => context; });
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(context as never);
    const el = document.body.appendChild(document.createElement('div'));
    const sent: string[] = [];
    const noop = () => undefined;
    const view = createTerm(el, {
      fontFamily: 'monospace', fontSize: 12, lineHeight: 1,
      onInput: (d) => sent.push(d), onReply: noop, onKey: noop, onFocus: noop, onBlur: noop, onRedraw: noop,
    });
    await new Promise<void>((r) => view.output(new TextEncoder().encode('\x1b[?1003h\x1b[?1006h'), r));
    const screen = el.querySelector('.xterm-screen')!;
    const fire = (type: string, button: number, buttons: number) =>
      screen.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button, buttons }));
    fire('mousedown', 2, 2);
    sent.length = 0;
    fire('mousedown', 0, 1);
    fire('mouseup', 0, 0);
    view.dispose();
    el.remove();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    expect(sent).toEqual(['\x1b[<0;1;1M', '\x1b[<0;1;1m']);
  });
});
