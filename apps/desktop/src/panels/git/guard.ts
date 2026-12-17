// 브랜치 옮기기를 막는 판정(spec/02 6.6절 •3). D7의 PR Checkout도 같은 판정을 쓴다.
// 막는 경우: 그 작업 트리에서 도는 하니스 세션이 있다(옮기면 세션의 작업 폴더가 발밑에서 바뀐다) · 충돌 처리 중이다 ·
// 커밋하지 않은 변경이 있다. 터미널(셸) 세션은 세지 않는다 — 사용자가 직접 git을 치는 곳이다.
// '그 작업 트리'는 폴더 글자가 아니라 git이 말하는 작업 트리 맨 위(`rev-parse --show-toplevel`, 링크를 푼 실제 경로)로 가린다.
// 같은 작업 트리의 하위 폴더를 워크스페이스로 연 세션도, 링크로 닿는 세션도 잡고, 격리 서브의 worktree는 자기 맨 위가 따로라
// 메인 폴더의 옮기기를 막지 않는다. 다른 워크스페이스의 세션도 센다.
import { t } from '../../i18n';
import { state } from '../../state/store';
import { gitStatus } from './api';

export type SwitchCheck = { ok: true } | { ok: false; reason: string };

const clean = (p: string) => (p.length > 1 ? p.replace(/\/+$/, '') : p);

/** 작업 트리 맨 위. git이 읽지 못하는 폴더(저장소가 아님·사라짐)는 글자 그대로다. */
async function topOf(path: string): Promise<string> {
  try {
    return clean((await gitStatus(path)).root);
  } catch {
    return clean(path);
  }
}

/** 작업 트리 `root`에서 도는 하니스 세션의 이름들(모든 워크스페이스의 세션을 본다). */
export async function runningSessionNames(root: string): Promise<string[]> {
  const running = new Map<string, { cwd: string; name: string }>();
  for (const list of Object.values(state.sessions)) {
    for (const s of list) {
      if (s.running && s.model !== null) running.set(s.sessionId, { cwd: s.cwd, name: s.title ?? s.sessionId });
    }
  }
  const tops = new Map<string, Promise<string>>();
  const topFor = (cwd: string) => {
    let p = tops.get(cwd);
    if (!p) tops.set(cwd, (p = clean(cwd) === root ? Promise.resolve(root) : topOf(cwd)));
    return p;
  };
  const same = await Promise.all([...running.values()].map(async (r) => ((await topFor(r.cwd)) === root ? r.name : null)));
  return same.filter((n): n is string => n !== null);
}

/**
 * `workspacePath`의 워크스페이스에서 브랜치를 옮겨도 되는지. `folder`는 옮길 작업 트리 안의 폴더로, 패널이 격리 서브의
 * worktree를 보고 있으면 그 폴더다(기본은 워크스페이스 폴더). 판정은 그 폴더가 속한 작업 트리 전체에 대한 것이다.
 */
export async function canSwitchBranch(workspacePath: string, folder: string = workspacePath): Promise<SwitchCheck> {
  let s;
  try {
    s = await gitStatus(folder);
  } catch (e) {
    return { ok: false, reason: e instanceof Error ? e.message : String(e) };
  }
  const names = await runningSessionNames(clean(s.root));
  if (names.length > 0) {
    const shown = names.slice(0, 3).join(', ') + (names.length > 3 ? ` +${names.length - 3}` : '');
    return { ok: false, reason: t('git.guard.sessions', [shown]) };
  }
  if (s.operation !== null || s.conflicts > 0) return { ok: false, reason: t('git.guard.conflict') };
  if (s.staged.length + s.changes.length > 0) return { ok: false, reason: t('git.guard.changes') };
  return { ok: true };
}
