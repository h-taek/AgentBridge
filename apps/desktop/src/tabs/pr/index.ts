// PR 탭(계획 D7, spec/02 6.7절, 목업 06): 오른쪽 GitHub 쪽의 PR 줄을 누르면 가운데에 열린다. 탭은 폴더와 번호(와 제목)만 되살린다.
import { t } from '../../i18n';
import type { PrTabData } from '../../panels/github/actions';
import { defineTabKind } from '../registry';
import { PrBody } from './Body';

export default defineTabKind<PrTabData>({
  id: 'pr',
  icon: 'pr',
  title: (tab) => {
    const head = t('pr.tab.title', [tab.data.number]);
    return tab.data.title ? `${head} ${tab.data.title}` : head;
  },
  Body: PrBody,
  serialize: (data) => data,
  restore: (json) => {
    const d = json as Partial<Record<keyof PrTabData, unknown>> | null;
    if (!d || typeof d.cwd !== 'string' || !d.cwd || typeof d.number !== 'number' || !Number.isInteger(d.number)) return null;
    return {
      cwd: d.cwd,
      number: d.number,
      repo: typeof d.repo === 'string' && d.repo ? d.repo : undefined,
      title: typeof d.title === 'string' ? d.title : undefined,
    };
  },
});
