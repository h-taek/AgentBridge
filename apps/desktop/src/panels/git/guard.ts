// 브랜치 옮기기를 막는 판정(spec/02 6.6절 •3). D7의 PR Checkout도 같은 판정을 쓴다.
// 막는 경우: 그 폴더에서 도는 하니스 세션이 있다(옮기면 세션의 작업 폴더가 발밑에서 바뀐다) · 충돌 처리 중이다 ·
// 커밋하지 않은 변경이 있다. 터미널(셸) 세션은 세지 않는다 — 사용자가 직접 git을 치는 곳이다.
// 격리 서브의 worktree는 자기 폴더가 따로라 메인 폴더의 옮기기를 막지 않는다(세션의 `cwd`가 그 폴더인 것만 센다).
import { t } from '../../i18n';
import { state } from '../../state/store';
import { gitStatus } from './api';

export type SwitchCheck = { ok: true } | { ok: false; reason: string };

const clean = (p: string) => (p.length > 1 ? p.replace(/\/+$/, '') : p);

/** 그 폴더에서 도는 하니스 세션의 이름들. */
export function runningSessionNames(workspacePath: string, folder: string): string[] {
  return (state.sessions[workspacePath] ?? [])
    .filter((s) => s.running && s.model !== null && clean(s.cwd) === clean(folder))
    .map((s) => s.title ?? s.sessionId);
}

/**
 * `workspacePath`의 워크스페이스에서 브랜치를 옮겨도 되는지. `folder`는 옮길 작업 트리 폴더로, 패널이 격리 서브의
 * worktree를 보고 있으면 그 폴더다(기본은 워크스페이스 폴더).
 */
export async function canSwitchBranch(workspacePath: string, folder: string = workspacePath): Promise<SwitchCheck> {
  const names = runningSessionNames(workspacePath, folder);
  if (names.length > 0) {
    const shown = names.slice(0, 3).join(', ') + (names.length > 3 ? ` +${names.length - 3}` : '');
    return { ok: false, reason: t('git.guard.sessions', [shown]) };
  }
  let s;
  try {
    s = await gitStatus(folder);
  } catch (e) {
    return { ok: false, reason: e instanceof Error ? e.message : String(e) };
  }
  if (s.operation !== null || s.conflicts > 0) return { ok: false, reason: t('git.guard.conflict') };
  if (s.staged.length + s.changes.length > 0) return { ok: false, reason: t('git.guard.changes') };
  return { ok: true };
}
