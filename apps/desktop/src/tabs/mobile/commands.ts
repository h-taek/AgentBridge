// '모바일 열기' 명령(spec/02 6.3절). 초점 워크스페이스의 모바일 탭을 연다. 탭 id가 경로로 정해져 있어 이미 열려 있으면 새로 만들지 않고
// 그 탭으로 초점만 옮긴다(actions.openTab). 단축키는 두지 않는다. 홈 화면(워크스페이스 없음)에서는 실행하지 않는다.
import { registerCommand } from '../../commands/registry';
import { t } from '../../i18n';
import { activePath } from '../../state/actions';
import { openTab, state } from '../../state/store';
import { mobileTab } from './model';

registerCommand({
  id: 'mobile.open',
  titleKey: 'mobile.cmd.open',
  descKey: 'mobile.cmd.open.desc',
  when: () => activePath(state) !== null,
  run: (groupId) => {
    const path = activePath(state);
    if (path === null) return;
    openTab(path, mobileTab(path, t('mobile.tab.title')), { groupId, focus: true });
  },
});
