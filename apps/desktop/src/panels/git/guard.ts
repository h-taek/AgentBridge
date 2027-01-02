import { samePath } from '../../core/ref';
// 브랜치를 옮기기 전에 묻기(spec/02 6.6절). PR Checkout도 쓴다. 막지는 않는다. 덮어쓸 변경이나 충돌은 git이 거절한다.
// 그 작업 트리에서 지금 턴이 도는 하니스 세션이 있을 때만 묻는다(에이전트가 고치던 파일이 다른 브랜치에 섞인다). 터미널(셸) 세션은 세지 않는다.
// '그 작업 트리'는 폴더 글자가 아니라 git이 말하는 작업 트리 맨 위(`rev-parse --show-toplevel`, 링크를 푼 실제 경로)로 가린다.
// 같은 작업 트리의 하위 폴더를 워크스페이스로 연 세션도, 링크로 닿는 세션도 세고, 격리 서브의 worktree는 맨 위가 따로라 세지 않는다.
import { t } from '../../i18n';
import { confirm } from '../../overlays';
import { state } from '../../state/store';
import { gitToplevel } from './api';

/** 작업 트리 `root`에서 턴이 도는 하니스 세션의 이름들(모든 워크스페이스의 세션을 본다). */
async function workingSessions(root: string): Promise<string[]> {
  const working = new Map<string, { cwd: string; name: string }>();
  for (const s of Object.values(state.sessions).flat()) {
    if (s.running && s.activity === 'running' && s.model !== null) working.set(s.sessionId, { cwd: s.cwd, name: s.title ?? s.sessionId });
  }
  const names = await Promise.all(
    [...working.values()].map(async ({ cwd, name }) => {
      const top = samePath(cwd, root) ? root : await gitToplevel(cwd).catch(() => null);
      return top !== null && samePath(top, root) ? [name] : [];
    }),
  );
  return names.flat();
}

/** `folder`가 속한 작업 트리의 브랜치를 옮겨도 되는지. 작업 중인 세션이 있으면 사용자에게 묻는다. */
export async function confirmSwitch(folder: string): Promise<boolean> {
  const root = await gitToplevel(folder).catch(() => null);
  const names = root === null ? [] : await workingSessions(root);
  if (names.length === 0) return true;
  const choice = await confirm({
    probe: 'overlay.branchSwitch',
    title: t('git.guard.title'),
    body: t('git.guard.body'),
    list: names,
    actions: [
      { id: 'cancel', label: t('shell.common.cancel') },
      { id: 'switch', label: t('git.guard.switch'), primary: true },
    ],
  });
  return choice === 'switch';
}
