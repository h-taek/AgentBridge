// 오른쪽 패널 'GitHub' 쪽(계획 6절 D7, spec/02 6.7절).
import { definePanel } from '../registry';
import { GithubBody } from './Panel';

export default definePanel({
  id: 'github',
  icon: 'github',
  Body: GithubBody,
});
