// 단축키 등록부(계획 3.7절, spec/02 6.8절 표).
import { afterEach, describe, expect, it, vi } from 'vitest';
import { confirm, openMenu, overlayState } from '../overlays';
import { listenKeybindings, matches, registerCommand } from './registry';

const press = (init: KeyboardEventInit) => {
  const e = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });
  window.dispatchEvent(e);
  return e;
};

describe('matches', () => {
  // 잡는 결함: ⌥를 누르면 macOS가 e.key를 다른 글자('«')로 바꿔 ⌥⌘\ 같은 단축키가 안 듣고, 수식키를 덜 따져 ⌥⌘\가 ⌘\로도 돈다.
  it('matches by key position and exact modifiers', () => {
    const altCmdBackslash = { code: 'Backslash', key: '«', altKey: true, metaKey: true, ctrlKey: false, shiftKey: false };
    expect(matches('Alt+Cmd+\\', altCmdBackslash)).toBe(true);
    expect(matches('Cmd+\\', altCmdBackslash)).toBe(false);
    expect(matches('Shift+Cmd+W', { code: 'KeyW', key: 'W', shiftKey: true, metaKey: true, altKey: false, ctrlKey: false })).toBe(true);
    expect(matches('Cmd+W', { code: 'KeyW', key: 'W', shiftKey: true, metaKey: true, altKey: false, ctrlKey: false })).toBe(false);
  });
});

describe('listenKeybindings', () => {
  let off: () => void = () => {};
  afterEach(() => off());

  // 잡는 결함: when이 거짓인 명령이 단축키로 돌거나, 확인 창·메뉴가 떠 있는 동안 ⌘W 등이 뒤의 탭을 닫는다.
  it('runs only when the command applies and no dialog or menu is open', async () => {
    let applies = false;
    const run = vi.fn();
    const unregister = registerCommand({ id: 't.close', titleKey: 'x', descKey: 'x', keybinding: 'Cmd+W', when: () => applies, run });
    off = listenKeybindings();

    expect(press({ code: 'KeyW', key: 'w', metaKey: true }).defaultPrevented).toBe(false);
    applies = true;
    const pending = confirm({ title: 'q', actions: [{ id: 'ok', label: 'ok' }] });
    press({ code: 'KeyW', key: 'w', metaKey: true });
    expect(run).not.toHaveBeenCalled();

    // 확인 창을 닫으면 다시 듣는다.
    overlayState.dialog()!.resolve(null);
    await pending;
    expect(press({ code: 'KeyW', key: 'w', metaKey: true }).defaultPrevented).toBe(true);
    expect(run).toHaveBeenCalledTimes(1);

    // 메뉴가 열린 동안에도 받지 않는다(⌘N이 메뉴 뒤에서 새 세션을 연다).
    const menu = openMenu(new DOMRect(0, 0, 0, 0), [{ id: 'a', label: 'a' }]);
    press({ code: 'KeyW', key: 'w', metaKey: true });
    expect(run).toHaveBeenCalledTimes(1);
    overlayState.menu()!.resolve(null);
    await menu;
    unregister();
  });
});
