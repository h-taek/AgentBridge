// Spec/02 6.8 · 6.14절의 단축키. Mod는 화면이 도는 기기의 주 보조 키다.
import { hostOs, type Os } from './index.ts';

export type Binding = string | Record<Os, string>;

export function resolveBinding(binding: Binding, os: Os = hostOs): string {
  const text = typeof binding === 'string' ? binding : binding[os];
  return text.replace(/\bMod(?=\+)/g, os === 'windows' ? 'Ctrl' : 'Cmd');
}

interface Chord {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  cmd: boolean;
  key: string;
}

export function parseKeybinding(text: string): Chord {
  const parts = text.split('+');
  // 'Cmd++' 같은 경우를 위해 끝이 빈 칸이면 '+'가 키다.
  const key = parts[parts.length - 1] === '' ? '+' : parts[parts.length - 1];
  const mods = new Set(parts.slice(0, -1).map((m) => m.toLowerCase()));
  return { ctrl: mods.has('ctrl'), alt: mods.has('alt'), shift: mods.has('shift'), cmd: mods.has('cmd'), key: key.toLowerCase() };
}

const CODE_KEYS: Record<string, string> = {
  Backslash: '\\',
  Backquote: '`',
  Comma: ',',
  Period: '.',
  Slash: '/',
  Semicolon: ';',
  Quote: "'",
  BracketLeft: '[',
  BracketRight: ']',
  Minus: '-',
  Equal: '=',
  Enter: 'enter',
  Escape: 'escape',
  Backspace: 'backspace',
  Tab: 'tab',
  Space: 'space',
};

/** 눌린 키의 글자. ⌥를 누르면 e.key가 다른 글자로 바뀌므로 자판 위치(e.code)로 정한다. */
export function keyOf(e: Pick<KeyboardEvent, 'code' | 'key'>): string {
  if (/^Key[A-Z]$/.test(e.code)) return e.code.slice(3).toLowerCase();
  if (/^Digit[0-9]$/.test(e.code)) return e.code.slice(5);
  return CODE_KEYS[e.code] ?? e.key.toLowerCase();
}

type KeyEvent = Pick<KeyboardEvent, 'code' | 'key' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey'>;

export function matches(binding: Binding, e: KeyEvent, os: Os = hostOs): boolean {
  const c = parseKeybinding(resolveBinding(binding, os));
  return c.ctrl === e.ctrlKey && c.alt === e.altKey && c.shift === e.shiftKey && c.cmd === e.metaKey && c.key === keyOf(e);
}

const MODIFIERS = [
  ['ctrl', '⌃', 'Ctrl'],
  ['alt', '⌥', 'Alt'],
  ['shift', '⇧', 'Shift'],
  ['cmd', '⌘', 'Win'],
] as const;

const MAC_KEY_LABEL: Record<string, string> = { enter: '↵', backspace: '⌫', arrowdown: '↓' };

export function keyCaps(binding: Binding, os: Os = hostOs): string[] {
  const c = parseKeybinding(resolveBinding(binding, os));
  const order = os === 'windows' ? [MODIFIERS[0], MODIFIERS[2], MODIFIERS[1], MODIFIERS[3]] : MODIFIERS;
  const mods = order.filter(([mod]) => c[mod]).map(([, mac, windows]) => os === 'windows' ? windows : mac);
  const label = os === 'macos' ? MAC_KEY_LABEL[c.key] : undefined;
  return [...mods, label ?? c.key[0].toUpperCase() + c.key.slice(1)];
}

export function formatKeybinding(binding: Binding, os: Os = hostOs): string {
  return keyCaps(binding, os).join(os === 'windows' ? '+' : '');
}

type Modifiers = Pick<KeyboardEvent, 'ctrlKey' | 'altKey' | 'metaKey'>;
export const primaryModifier = (e: Pick<Modifiers, 'ctrlKey' | 'metaKey'>, os: Os = hostOs): boolean =>
  os === 'windows' ? e.ctrlKey : e.metaKey;
export const hasControlModifier = (e: Modifiers): boolean => e.ctrlKey || e.altKey || e.metaKey;

export const fileKeys = {
  reveal: { macos: 'Alt+Cmd+R', windows: 'Alt+Shift+R' },
  copyPath: { macos: 'Alt+Cmd+C', windows: 'Alt+Shift+C' },
  copyRelativePath: 'Alt+Shift+Mod+C',
  rename: { macos: 'Enter', windows: 'F2' },
  remove: { macos: 'Cmd+Backspace', windows: 'Delete' },
  open: { macos: 'Cmd+ArrowDown', windows: 'Enter' },
} satisfies Record<string, Binding>;

export function fileKeyLabel(action: keyof typeof fileKeys, os: Os = hostOs): string {
  if (os === 'macos' && action === 'copyRelativePath') return '⇧⌥⌘C';
  return formatKeybinding(fileKeys[action], os);
}

export const editorKeys = {
  findNext: { macos: 'Cmd+G', windows: 'F3' },
  gotoLine: { macos: 'Alt+Cmd+G', windows: 'Ctrl+G' },
  redo: { macos: 'Shift+Cmd+Z', windows: 'Ctrl+Y' },
} satisfies Record<string, Binding>;
