// 브라우저 탭의 웹 페이지에 초점이 있어도 앱이 받는 단축키(spec/02 6.8절). 그 키 입력은 페이지로만 가서 listenKeybindings가 못 보므로,
// 백엔드(src-tauri/src/keys)가 macOS에서 먼저 보고 `keys:command`로 알린다. 여기서는 맡길 단축키를 넘기고 알림을 명령으로 돌린다.
import { listen } from '@tauri-apps/api/event';
import { call } from '../invoke';
import { allCommands, runCommand } from './registry';

/** 공통 틀이 한 번 부른다. 메인 문서를 새로 불러오면 다시 불려 목록을 통째로 바꾼다. */
export function startWebPageKeys(): () => void {
  const bindings = allCommands()
    .filter((c) => c.overWebPage && c.keybinding)
    .map((c) => ({ id: c.id, binding: c.keybinding! }));
  void call('keys_reserve', { bindings }).catch(() => undefined);
  const off = listen<{ id: string }>('keys:command', (e) => void runCommand(e.payload.id));
  return () => void off.then((f) => f()).catch(() => undefined);
}
