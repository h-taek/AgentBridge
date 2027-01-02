// ⌘K — 검색 창(명령 팔레트 겸용)을 연다. 공통 틀의 왼쪽 메뉴 '검색'도 이 명령을 부른다(shell/LeftPanel.tsx).
import { registerCommand } from '../../commands/registry';
import { activePath } from '../../state/actions';
import { state } from '../../state/store';
import { ensureSearchMounted } from './mount';
import { openSearch, toggleSearch } from './state';

registerCommand({
  id: 'search.open',
  titleKey: 'search.cmd.open',
  descKey: 'search.cmd.open.desc',
  keybinding: 'Mod+K',
  run: () => {
    ensureSearchMounted();
    toggleSearch();
  },
});

// ⌘⇧P — '>'를 넣은 채로 검색 창을 연다(명령만 찾는다, VS Code 명령 팔레트). 떠 있으면 닫는다.
registerCommand({
  id: 'search.commands',
  titleKey: 'search.cmd.commands',
  descKey: 'search.cmd.commands.desc',
  keybinding: 'Shift+Mod+P',
  run: () => {
    ensureSearchMounted();
    openSearch('>');
  },
});

// ⌘⇧G — '$'를 넣은 채로 검색 창을 연다(경로로 열기, Finder의 '폴더로 이동'). 편집기의 '이전 찾기'보다 먼저 받는다.
// 열 곳이 있어야 하므로 열린 워크스페이스가 없으면 쓸 수 없다.
registerCommand({
  id: 'search.path',
  titleKey: 'search.cmd.path',
  descKey: 'search.cmd.path.desc',
  keybinding: 'Shift+Mod+G',
  when: () => activePath(state) !== null,
  run: () => {
    ensureSearchMounted();
    openSearch('$');
  },
});
