// Git 패널에서 사용자가 하는 일: 스테이징 · 커밋 다섯 방식 · 푸시 · 브랜치 옮기기 · 에이전트에게 커밋 메시지 맡기기.
// 실패는 알림으로 보이고, 끝나면 늘 상태를 다시 읽는다.
import { request } from '../../core/client';
import { t } from '../../i18n';
import { AppError } from '../../invoke';
import { toast } from '../../overlays';
import { sessionIdOf } from '../../state/actions';
import { openWorkspace, state } from '../../state/store';
import { gitCommit, gitPush, gitSwitch, gitStage, gitUnstage, type Change, type CommitMode } from './api';
import { canSwitchBranch } from './guard';
import type { GitHandle } from './model';

/** 에이전트에게 보내는 말(spec/02 6.6절 •1.5 그대로). */
export const COMMIT_MESSAGE_PROMPT = '지금 스테이징된 변경으로 커밋 메시지 한 개를 써서 답의 마지막 줄에 적어라';

const text = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** 변경 줄이 건드리는 경로. 이름 바뀐 파일은 옛 경로도 함께 다뤄야 인덱스에서 온전히 되돌아간다. */
export function pathsOf(c: Change): string[] {
  return c.origPath ? [c.path, c.origPath] : [c.path];
}

export async function stage(h: GitHandle, paths: string[] | null): Promise<void> {
  try {
    await gitStage(h.cwd, paths);
  } catch (e) {
    void toast({ kind: 'error', message: t('git.err.stage', [text(e)]) });
  }
  await h.refresh();
}

export async function unstage(h: GitHandle, paths: string[] | null): Promise<void> {
  try {
    await gitUnstage(h.cwd, paths);
  } catch (e) {
    void toast({ kind: 'error', message: t('git.err.unstage', [text(e)]) });
  }
  await h.refresh();
}

export const isAmend = (mode: CommitMode) => mode === 'amend' || mode === 'amend-push';

/** 스테이징된 변경만 커밋한다. 일반 커밋은 메시지가 비면 알리고 하지 않는다(수정은 비면 직전 메시지를 쓴다). */
export async function commit(h: GitHandle, mode: CommitMode): Promise<void> {
  if (h.view.busy || !h.view.status || h.view.status.staged.length === 0) return;
  const message = h.view.message;
  if (!isAmend(mode) && message.trim() === '') {
    void toast({ kind: 'warn', message: t('git.err.emptyMessage') });
    return;
  }
  h.setBusy(true);
  try {
    await gitCommit(h.cwd, message, mode);
    h.setMessage('');
  } catch (e) {
    const data = e instanceof AppError ? (e.data as { step?: string; committed?: boolean } | undefined) : undefined;
    if (data?.committed) {
      h.setMessage('');
      void toast({ kind: 'error', message: t('git.err.afterCommit', [t(`git.step.${data.step ?? 'push'}`), text(e)]) });
    } else {
      void toast({ kind: 'error', message: t('git.err.commit', [text(e)]) });
    }
  } finally {
    h.setBusy(false);
    await h.refresh();
  }
}

/** 푸시할 수 있는가: 브랜치 위이고(분리된 HEAD가 아님) 커밋이 있으며, 원격 짝이 없거나 원격보다 앞선 커밋이 있다(spec/02 6.6절). */
export function canPush(h: GitHandle): boolean {
  const b = h.view.status?.branch;
  return !h.view.busy && !!b?.head && !!b.oid && (b.upstream === null || b.ahead > 0);
}

/** 지금 브랜치를 푸시한다(Graph 머리 줄). 끝나면 상태와 Graph를 다시 읽는다(원격 표지가 옮겨 간다). */
export async function push(h: GitHandle): Promise<void> {
  if (!canPush(h)) return;
  h.setBusy(true);
  try {
    await gitPush(h.cwd);
  } catch (e) {
    void toast({ kind: 'error', message: t('git.err.push', [text(e)]) });
  } finally {
    h.setBusy(false);
    await h.reloadGraph();
  }
}

/** 워크스페이스의 초점 세션: 초점 그룹의 활성 탭이 세션·터미널 탭이면 그 세션. */
export function focusSession(workspacePath: string) {
  const w = state.workspaces.find((x) => x.path === workspacePath);
  const g = w?.groups[w.focusGroupId];
  const tab = g?.tabs.find((x) => x.id === g.activeTabId);
  const id = tab ? sessionIdOf(tab) : null;
  return id ? (state.sessions[workspacePath]?.find((s) => s.sessionId === id) ?? null) : null;
}

/** 초점 세션의 에이전트에게 커밋 메시지를 맡긴다. 사용자가 답을 보고 칸에 옮긴다. */
export async function askAgentForMessage(workspacePath: string): Promise<void> {
  const s = focusSession(workspacePath);
  if (!s) {
    void toast({ kind: 'info', message: t('git.gen.noSession') });
    return;
  }
  if (s.model === null || s.kind === 'shell') {
    void toast({ kind: 'info', message: t('git.gen.shell') });
    return;
  }
  if (!s.running) {
    void toast({ kind: 'info', message: t('git.gen.ended') });
    return;
  }
  try {
    await request('session.sendPrompt', { sessionId: s.sessionId, text: COMMIT_MESSAGE_PROMPT });
    void toast({ kind: 'info', message: t('git.gen.sent', [s.title ?? s.sessionId]) });
  } catch (e) {
    void toast({ kind: 'error', message: t('git.err.generate', [text(e)]) });
  }
}

export type SwitchTarget = { kind: 'local' | 'remote' | 'new'; name: string; /** 다른 워크스페이스에 걸려 있으면 그 폴더. */ worktree?: string | null };

/**
 * 브랜치를 옮긴다. 다른 worktree에 걸린 브랜치는 옮기는 대신 그 워크스페이스를 연다. 새 브랜치는 지금 커밋에서 만들어 파일이
 * 바뀌지 않으므로 막지 않는다(VS Code와 같다). 지역·원격 브랜치는 `canSwitchBranch`가 막는다.
 */
export async function switchTo(h: GitHandle, target: SwitchTarget): Promise<boolean> {
  if (target.worktree) {
    openWorkspace(target.worktree);
    return true;
  }
  if (target.kind !== 'new') {
    const check = await canSwitchBranch(h.workspacePath, h.cwd);
    if (!check.ok) {
      void toast({ kind: 'warn', message: check.reason });
      return false;
    }
  }
  try {
    await gitSwitch(h.cwd, target.kind, target.name);
    return true;
  } catch (e) {
    void toast({ kind: 'error', message: t('git.err.switch', [text(e)]) });
    return false;
  } finally {
    await h.refresh();
  }
}
