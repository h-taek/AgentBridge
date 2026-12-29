// 오른쪽 패널 'GitHub' 쪽(계획 6절 D7, spec/02 6.7절). 머리 아이콘 옆 작은 수는 열린 PR 수(All Open)다(spec/02 6.1절).
import { definePanel } from '../registry';
import { handleFor, openBadge } from './model';
import { GithubBody } from './Panel';

export default definePanel({
  id: 'github',
  icon: 'github',
  Body: GithubBody,
  badge: ({ workspacePath, cwd }) => {
    const h = handleFor(cwd, workspacePath);
    h.ensureRead();
    return openBadge(h.view.data);
  },
});
