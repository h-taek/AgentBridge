// '모니터 열기' 명령(spec/02 6.9절, 계획 D9 확정: 명령으로만 연다). 초점 워크스페이스의 모니터 탭을 연다.
// 탭 id가 경로로 정해져 있어 이미 열려 있으면 새로 만들지 않고 그 탭으로 초점만 옮긴다(actions.openTab).
// 단축키는 두지 않는다. 홈 화면(워크스페이스 없음)에서는 실행하지 않는다.
import { registerCommand } from '../../commands/registry';
import { t } from '../../i18n';
import { activePath } from '../../state/actions';
import { openTab, state } from '../../state/store';
import { monitorTab } from './model';

registerCommand({
  id: 'monitor.open',
  titleKey: 'monitor.cmd.open',
  descKey: 'monitor.cmd.open.desc',
  when: () => activePath(state) !== null,
  run: (groupId) => {
    const path = activePath(state);
    if (path === null) return;
    openTab(path, monitorTab(path, t('monitor.tab.title')), { groupId, focus: true });
  },
});
