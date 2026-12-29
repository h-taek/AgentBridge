// 오른쪽 패널 'Git' 쪽(계획 6절 D6.1). 머리 아이콘 옆 작은 수는 바뀐 파일 수(스테이징된 것 + 변경)다.
import { badgeCount } from '../badge';
import { definePanel } from '../registry';
import { handleFor } from './model';
import { GitBody } from './Panel';

export default definePanel({
  id: 'git',
  icon: 'git',
  Body: GitBody,
  badge: ({ workspacePath, cwd }) => {
    const n = handleFor(cwd, workspacePath).count();
    return n > 0 ? badgeCount(n) : null;
  },
});
