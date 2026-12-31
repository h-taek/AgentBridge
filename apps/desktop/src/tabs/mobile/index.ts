// 모바일 탭 종류(계획 D10, spec/02 6.3절). 탭은 워크스페이스 경로와 고른 기기를 저장하고 화면은 백엔드에서 다시 받는다.
// 여는 길은 명령 '모바일 열기'(commands.ts) 하나다. 자동으로 열지 않는다.
import { t } from '../../i18n';
import { defineTabKind } from '../registry';
import { MobileBody } from './Body';
import { restoreMobileData, type MobileData } from './model';

export default defineTabKind<MobileData>({
  id: 'mobile',
  icon: 'phone',
  title: (tab) => tab.data.device?.name ?? t('mobile.tab.title'),
  Body: MobileBody,
  serialize: (data) => data,
  restore: restoreMobileData,
});
