// 브랜치 옮기기를 막는 판정(spec/02 6.6절 •3). D7의 PR Checkout도 같은 판정을 쓴다.
// 막는 경우: 그 작업 트리에서 도는 하니스 세션이 있다(옮기면 세션의 작업 폴더가 발밑에서 바뀐다) · 충돌 처리 중이다 ·
// 커밋하지 않은 변경이 있다. 터미널(셸) 세션은 세지 않는다 — 사용자가 직접 git을 치는 곳이다.
// '그 작업 트리'는 폴더 글자가 아니라 git이 말하는 작업 트리 맨 위(`rev-parse --show-toplevel`, 링크를 푼 실제 경로)로 가린다.
// 같은 작업 트리의 하위 폴더를 워크스페이스로 연 세션도, 링크로 닿는 세션도 잡고, 격리 서브의 worktree는 자기 맨 위가 따로라
// 메인 폴더의 옮기기를 막지 않는다. 다른 워크스페이스의 세션도 센다. 세션 폴더의 맨 위는 `git_toplevel`(가벼운 명령)로 구하고,
// Git 저장소가 아니라고 확인된(`not-a-repo`) 폴더의 세션은 어느 작업 트리도 아니므로 센 대상에서 뺀다. 그 밖의 이유로
// 구하지 못하면(시한 초과·권한 등) 같은 작업 트리일 수도 있어 허락하지 않고 막는다.
import { t } from '../../i18n';
import { state } from '../../state/store';
import { gitStatus, gitToplevel } from './api';

export type SwitchCheck = { ok: true } | { ok: false; reason: string };

const clean = (p: string) => (p.length > 1 ? p.replace(/\/+$/, '') : p);

/** 폴더가 Git 저장소가 아니라고 확인됐다는 표시(작업 트리 맨 위 경로가 아니다). */
const NOT_A_REPO = Symbol('not-a-repo');
const isNotARepo = (e: unknown) => (e as { data?: { reason?: unknown } } | null)?.data?.reason === 'not-a-repo';

/**
 * 작업 트리 `root`에서 도는 하니스 세션의 이름들(모든 워크스페이스의 세션을 본다). 세션 폴더의 맨 위를 확인하지 못한 세션은
 * `unchecked`에 담는다 — 같은 작업 트리일 수도 있어 옮기기를 허락하는 근거로 쓰지 않는다.
 */
export async function runningSessions(root: string): Promise<{ names: string[]; unchecked: string[] }> {
  const running = new Map<string, { cwd: string; name: string }>();
  for (const list of Object.values(state.sessions)) {
    for (const s of list) {
      if (s.running && s.model !== null) running.set(s.sessionId, { cwd: s.cwd, name: s.title ?? s.sessionId });
    }
  }
  const tops = new Map<string, Promise<string | null | typeof NOT_A_REPO>>();
  const topFor = (cwd: string) => {
    let p = tops.get(cwd);
    if (!p) {
      p = clean(cwd) === root ? Promise.resolve(root) : gitToplevel(cwd).then(clean, (e) => (isNotARepo(e) ? NOT_A_REPO : null));
      tops.set(cwd, p);
    }
    return p;
  };
  const names: string[] = [];
  const unchecked: string[] = [];
  await Promise.all(
    [...running.values()].map(async (r) => {
      const top = await topFor(r.cwd);
      if (top === NOT_A_REPO) return;
      if (top === null) unchecked.push(r.name);
      else if (top === root) names.push(r.name);
    }),
  );
  return { names, unchecked };
}

const shown = (names: string[]) => names.slice(0, 3).join(', ') + (names.length > 3 ? ` +${names.length - 3}` : '');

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
  const { names, unchecked } = await runningSessions(clean(s.root));
  if (names.length > 0) return { ok: false, reason: t('git.guard.sessions', [shown(names)]) };
  // 세션 폴더를 확인하지 못했으면 같은 작업 트리가 아니라고 단정하지 않고 막는다.
  if (unchecked.length > 0) return { ok: false, reason: t('git.guard.unknownSession', [shown(unchecked)]) };
  if (s.operation !== null || s.conflicts > 0) return { ok: false, reason: t('git.guard.conflict') };
  if (s.staged.length + s.changes.length > 0) return { ok: false, reason: t('git.guard.changes') };
  return { ok: true };
}
