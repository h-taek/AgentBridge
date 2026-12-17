// 브라우저 탭의 명령(계획 3.7절). 검색 창의 '명령' 묶음에서 새 브라우저 탭을 연다.
import { registerCommand } from '../../commands/registry';
import { state } from '../../state/store';
import { openBrowserTab } from './open';

registerCommand({
  id: 'browser.open',
  titleKey: 'browser.cmd.open',
  descKey: 'browser.cmd.open.desc',
  when: () => state.focusPath !== null,
  run: () => openBrowserTab(state.focusPath!),
});
