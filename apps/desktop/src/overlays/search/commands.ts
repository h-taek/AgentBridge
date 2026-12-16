// ⌘K — 검색 창(명령 팔레트 겸용)을 연다. 공통 틀의 왼쪽 메뉴 '검색'도 이 명령을 부른다(shell/LeftPanel.tsx).
import { registerCommand } from '../../commands/registry';
import { ensureSearchMounted } from './mount';
import { toggleSearch } from './state';

registerCommand({
  id: 'search.open',
  titleKey: 'search.cmd.open',
  descKey: 'search.cmd.open.desc',
  keybinding: 'Cmd+K',
  run: () => {
    ensureSearchMounted();
    toggleSearch();
  },
});
