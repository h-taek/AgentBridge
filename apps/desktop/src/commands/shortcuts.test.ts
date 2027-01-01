// spec/02 6.8절 단축키 표(열여섯)가 명령 등록부에 있고, 키 입력 하나가 그 명령 하나에만 묶이는지 본다.
import { describe, expect, it } from 'vitest';
import './all';
import { allCommands, matches, matchesCommandKey, resolveBinding } from './registry';
import { webPageBindings } from './webPageKeys';

type Mods = { cmd?: boolean; shift?: boolean; alt?: boolean; ctrl?: boolean };
/** 표의 한 줄: 단축키 글, 입력 한 번(code·key·수식키), 묶여야 할 명령 id. spec 표를 그대로 옮긴다. */
const SPEC: { binding: string; code: string; key: string; mods: Mods; id: string }[] = [
  { binding: 'Cmd+N', code: 'KeyN', key: 'n', mods: { cmd: true }, id: 'shell.newSession' },
  { binding: 'Cmd+K', code: 'KeyK', key: 'k', mods: { cmd: true }, id: 'search.open' },
  { binding: 'Cmd+,', code: 'Comma', key: ',', mods: { cmd: true }, id: 'shell.settings' },
  { binding: 'Cmd+B', code: 'KeyB', key: 'b', mods: { cmd: true }, id: 'shell.toggleSidebar' },
  { binding: 'Ctrl+`', code: 'Backquote', key: '`', mods: { ctrl: true }, id: 'shell.newTerminal' },
  { binding: 'Cmd+W', code: 'KeyW', key: 'w', mods: { cmd: true }, id: 'shell.closeTab' },
  { binding: 'Shift+Cmd+W', code: 'KeyW', key: 'W', mods: { cmd: true, shift: true }, id: 'shell.closeWorkspace' },
  { binding: 'Cmd+\\', code: 'Backslash', key: '\\', mods: { cmd: true }, id: 'shell.splitRight' },
  // ⌥를 누르면 macOS가 e.key를 '«'로 바꾼다(registry.test.ts와 같은 입력).
  { binding: 'Alt+Cmd+\\', code: 'Backslash', key: '«', mods: { cmd: true, alt: true }, id: 'shell.sideBySide' },
  { binding: 'Cmd+=', code: 'Equal', key: '=', mods: { cmd: true }, id: 'shell.zoomIn' },
  { binding: 'Cmd+-', code: 'Minus', key: '-', mods: { cmd: true }, id: 'shell.zoomOut' },
  { binding: 'Cmd+0', code: 'Digit0', key: '0', mods: { cmd: true }, id: 'shell.zoomReset' },
  { binding: 'Shift+Cmd+P', code: 'KeyP', key: 'P', mods: { cmd: true, shift: true }, id: 'search.commands' },
  { binding: 'Shift+Cmd+G', code: 'KeyG', key: 'G', mods: { cmd: true, shift: true }, id: 'search.path' },
  { binding: 'Ctrl+Tab', code: 'Tab', key: 'Tab', mods: { ctrl: true }, id: 'shell.nextWorkspace' },
  { binding: 'Shift+Ctrl+Tab', code: 'Tab', key: 'Tab', mods: { ctrl: true, shift: true }, id: 'shell.prevWorkspace' },
];

const event = (row: (typeof SPEC)[number]) => ({
  code: row.code,
  key: row.key,
  metaKey: !!row.mods.cmd,
  shiftKey: !!row.mods.shift,
  altKey: !!row.mods.alt,
  ctrlKey: !!row.mods.ctrl,
});

describe('단축키 등록부', () => {
  // 잡는 결함: 표의 단축키가 빠지거나 글자가 틀리거나(설정 단축키 목록에서도 빠진다), 표에 없는 단축키가 몰래 붙는다.
  it('registers exactly the sixteen spec shortcuts', () => {
    const bound = allCommands()
      .flatMap((c) => c.keybinding ? [resolveBinding(c.keybinding, 'macos')] : [])
      .sort();
    expect(bound).toEqual(SPEC.map((r) => r.binding).sort());
  });

  // 잡는 결함: 브라우저 탭 안에서 앱이 가져가는 키가 spec과 달라, 페이지의 ⌘K·⌘B 같은 키를 앱이 빼앗거나 ⌃Tab·⌘W가 페이지에서 안 먹거나,
  // ⌘= · ⌘− · ⌘0이 페이지 배율이 아니라 앱 배율을 바꾼다(spec/02 6.3·6.8절).
  it('takes only the tab and window keys and the page zoom keys over a web page', () => {
    const over = webPageBindings()
      .map((b) => `${b.binding} ${b.id}`)
      .sort();
    expect(over).toEqual(
      [
        'Cmd+, shell.settings',
        'Cmd+N shell.newSession',
        'Cmd+W shell.closeTab',
        'Ctrl+Tab shell.nextWorkspace',
        'Shift+Cmd+W shell.closeWorkspace',
        'Shift+Ctrl+Tab shell.prevWorkspace',
        'Cmd+= browser.zoomIn',
        'Cmd+- browser.zoomOut',
        'Cmd+0 browser.zoomReset',
      ].sort(),
    );
  });

  // 잡는 결함: 명령이 다른 명령과 같은 키에 묶여 한 키 입력에 두 명령이 돌거나, 키 위치를 잘못 잡아 엉뚱한 명령이 돈다.
  it.each(SPEC)('$binding runs only its own command', (row) => {
    const hits = allCommands()
      .filter((c) => c.keybinding && matches(c.keybinding, event(row)))
      .map((c) => c.id);
    expect(hits).toEqual([row.id]);
  });

  it('Windows 터미널은 Ctrl+N · Ctrl+B · Ctrl+\\를 CLI에 넘기고 Ctrl+K를 앱이 받는다', () => {
    const hits = (code: string, key: string, terminal: boolean) => allCommands()
      .filter((c) => matchesCommandKey(c, { code, key, ctrlKey: true, metaKey: false, altKey: false, shiftKey: false }, 'windows', terminal))
      .map((c) => c.id);
    expect(hits('KeyN', 'n', false)).toEqual(['shell.newSession']);
    expect(hits('KeyB', 'b', false)).toEqual(['shell.toggleSidebar']);
    expect(hits('Backslash', '\\', false)).toEqual(['shell.splitRight']);
    expect(hits('KeyN', 'n', true)).toEqual([]);
    expect(hits('KeyB', 'b', true)).toEqual([]);
    expect(hits('Backslash', '\\', true)).toEqual([]);
    expect(hits('KeyK', 'k', true)).toEqual(['search.open']);
  });
});
