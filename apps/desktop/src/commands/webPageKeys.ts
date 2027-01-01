// 브라우저 탭의 웹 페이지에 초점이 있어도 앱이 받는 단축키(spec/02 6.8절). 그 키 입력은 페이지로만 가서 listenKeybindings가 못 보므로,
// 백엔드(src-tauri/src/keys)가 macOS에서 먼저 보고 `keys:command`로 알린다. 여기서는 맡길 단축키를 넘기고 알림을 명령으로 돌린다.
import { listen } from '@tauri-apps/api/event';
import { call } from '../invoke';
import { allCommands, resolveBinding, runCommand } from './registry';

/** 웹 페이지에 초점이 있을 때 앱이 받는 단축키와 그 명령: 페이지 전용 단축키, 아니면 페이지 위에서도 받는 앱 단축키. */
export function webPageBindings(): { id: string; binding: string }[] {
  return allCommands().flatMap((c) => {
    const binding = c.webPageKeybinding ?? (c.overWebPage ? c.keybinding : undefined);
    return binding ? [{ id: c.id, binding: resolveBinding(binding) }] : [];
  });
}

/** 공통 틀이 한 번 부른다. 메인 문서를 새로 불러오면 다시 불려 목록을 통째로 바꾼다. */
export function startWebPageKeys(): () => void {
  void call('keys_reserve', { bindings: webPageBindings() }).catch(() => undefined);
  const off = listen<{ id: string }>('keys:command', (e) => void runCommand(e.payload.id));
  return () => void off.then((f) => f()).catch(() => undefined);
}
