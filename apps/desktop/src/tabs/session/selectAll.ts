// 터미널의 ⌘A(spec/02 6.8절). 앱 메뉴의 '전체 선택'이 이 키를 먼저 가져가 xterm이 보지 못하므로, 터미널에 초점이 있는 동안 백엔드
// (src-tauri/src/keys)가 대신 받아 `keys:select-all`로 알린다.
import { listen } from '@tauri-apps/api/event';
import { hostOs } from '@ergane/ui/platform';
import { call } from '../../invoke';

let focused: (() => void) | null = null;

const claim = (on: boolean) => void call('keys_claim_select_all', { on }).catch(() => undefined);

/** 터미널이 초점을 얻었다. */
export function claimSelectAll(selectAll: () => void): void {
  if (hostOs !== 'macos') return;
  focused = selectAll;
  claim(true);
}

/** 그 터미널이 초점을 잃었거나 닫혔다. 이미 다른 터미널로 초점이 갔으면 아무 일도 하지 않는다. */
export function releaseSelectAll(selectAll: () => void): void {
  if (focused !== selectAll) return;
  focused = null;
  claim(false);
}

/** 공통 틀이 한 번 부른다. 앞 문서가 켜 둔 채 끝났을 수 있어 먼저 끈다. */
export function startTerminalSelectAll(): () => void {
  if (hostOs !== 'macos') return () => undefined;
  claim(false);
  const off = listen('keys:select-all', () => focused?.());
  return () => void off.then((f) => f()).catch(() => undefined);
}
