// 모니터 탭 종류(계획 D9, spec/02 6.3·6.9절). 탭은 워크스페이스 경로만 저장하고 항목은 core에서 다시 읽는다.
// 여는 길은 명령 '모니터 열기'(commands.ts) 하나다. 자동으로 열지 않는다.
import { t } from '../../i18n';
import { defineTabKind } from '../registry';
import { MonitorBody } from './Body';
import { restoreMonitorData, type MonitorData } from './model';

export default defineTabKind<MonitorData>({
  id: 'monitor',
  icon: 'chart',
  title: () => t('monitor.tab.title'),
  Body: MonitorBody,
  serialize: (data) => data,
  restore: restoreMonitorData,
});
