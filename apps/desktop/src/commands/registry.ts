// 명령과 단축키 등록부(계획 3.7절). 각 모듈이 자기 `commands.ts`에서 registerCommand를 부르고, 그 파일들은 all.ts의 glob이
// 불러 모은다(공통 틀이 all.ts를 부른다). 이 파일이 glob을 품으면 commands.ts가 이 파일보다 먼저 돌아 순환 초기화가 깨진다.
// 검색 창의 '명령' 묶음과 설정의 단축키 페이지(읽기 전용)가 allCommands를 읽는다.
//
// 단축키 글은 'Mod+N'처럼 보조 키와 키 하나를 +로 잇는다. Mod와 표시 이름은 화면이 도는 운영체제에서 푼다.
import { createSignal } from 'solid-js';
import { hostOs, keys, type Os } from '@ergane/ui/platform';
import { overlayState } from '../overlays';
import { searchOpen } from '../overlays/search/state';
import { everyWindow, shownIn } from '../ui/windows';

export const { editorKeys, fileKeyLabel, fileKeys, formatKeybinding, hasControlModifier, keyCaps, keyOf, matches, parseKeybinding, primaryModifier, resolveBinding } = keys;

export interface Command {
  id: string;
  /** i18n 키. */
  titleKey: string;
  descKey: string;
  keybinding?: string;
  /** Windows에서 터미널에 초점이 있으면 이 키는 CLI로 간다. */
  passThroughOnWindowsTerminal?: boolean;
  /** 브라우저 탭의 웹 페이지에 초점이 있어도 앱이 받는 단축키인가(spec/02 6.8절 — 탭·창을 다루는 키만). webPageKeys.ts가 백엔드에 넘긴다. */
  overWebPage?: boolean;
  /** 브라우저 탭의 웹 페이지에 초점이 있을 때만 이 명령을 부르는 단축키(앱 화면에서는 같은 키가 다른 명령이다 — ⌘=가 앱 배율 대신 페이지 배율).
   *  webPageKeys.ts가 백엔드에 넘긴다. */
  webPageKeybinding?: string;
  /** 거짓이면 단축키·검색 실행을 하지 않는다. */
  when?: () => boolean;
  /** `groupId`는 탭을 여는 명령을 칸의 '+'에서 부를 때 누른 칸이다. */
  run: (groupId?: string) => void | Promise<void>;
}

const [read, write] = createSignal(0);
const map = new Map<string, Command>();
const table = () => ({ map, read, bump: () => write((v) => v + 1) });

/** 등록한다. 같은 id면 바꾼다. 돌려받은 함수로 뺀다. */
export function registerCommand(command: Command): () => void {
  const t = table();
  t.map.set(command.id, command);
  t.bump();
  return () => {
    if (t.map.get(command.id) === command) {
      t.map.delete(command.id);
      t.bump();
    }
  };
}

/** 등록한 순서대로. Solid 안에서 부르면 등록이 바뀔 때 다시 계산된다. */
export function allCommands(): Command[] {
  const t = table();
  t.read();
  return [...t.map.values()];
}

export function getCommand(id: string): Command | undefined {
  return table().map.get(id);
}

export function commandKeyLabel(id: string): string | undefined {
  const binding = getCommand(id)?.keybinding;
  return binding ? formatKeybinding(binding) : undefined;
}

/** when이 참인 명령만 실행한다. 실행했으면 true. */
export async function runCommand(id: string, groupId?: string): Promise<boolean> {
  const c = table().map.get(id);
  if (!c || (c.when && !c.when())) return false;
  await c.run(groupId);
  return true;
}

// ─── 단축키 ───

/** 단축키가 맞는 명령을 찾는다(when이 참인 것). */
export function matchesCommandKey(c: Command, e: Parameters<typeof matches>[1], os: Os, terminal: boolean): boolean {
  return !(os === 'windows' && terminal && c.passThroughOnWindowsTerminal) && c.keybinding !== undefined && matches(c.keybinding, e, os);
}

export function commandForKey(
  e: Parameters<typeof matches>[1],
  os: Os = hostOs,
  terminal = false,
): Command | undefined {
  return allCommands().find((c) => matchesCommandKey(c, e, os, terminal) && (!c.when || c.when()));
}

/** 창마다 키 입력에서 단축키를 받는다(터미널·입력 칸보다 먼저, capture). 공통 틀이 한 번 부른다. */
export function listenKeybindings(): () => void {
  return everyWindow((target, id) => {
    const onKey = (e: KeyboardEvent) => {
      // 메뉴·확인 창이 이 창에 떠 있는 동안에는 단축키를 받지 않는다(그 오버레이의 키가 먼저다).
      if (e.isComposing || e.defaultPrevented || shownIn(overlayState.dialog(), id) || shownIn(overlayState.menu(), id)) return;
      const terminal = (e.target as Element | null)?.closest?.('.sterm-xterm') != null;
      const c = commandForKey(e, hostOs, terminal);
      if (!c) return;
      // 검색 창이 떠 있는 동안은 ⌘K(닫기)만 받는다. 나머지 키는 검색 창이 처리한다.
      if (searchOpen() && c.id !== 'search.open') return;
      e.preventDefault();
      e.stopPropagation();
      void c.run();
    };
    target.addEventListener('keydown', onKey, true);
    return () => target.removeEventListener('keydown', onKey, true);
  });
}
