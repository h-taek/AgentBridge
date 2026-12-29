// 세션 이름 바꾸기·삭제 명령. 사이드바 목록과 세션 탭 위 목록(5-2)이 같은 명령을 부르므로 확인 창 문구와
// 삭제 경로는 여기 한 곳에만 둔다. 인자는 session.list의 한 줄(SessionListItem)이나 { sessionId }다.
import * as vscode from 'vscode';
import type { SubReceipt } from '@ergane/ui/protocol';
import type { CoreApi } from '../core/coreApi';
import { sentence } from '../core/language';
import * as output from '../log/output';
import { planDeleteConfirm, rowKindOf, subsBelow, toSessionEntries, type SessionEntry } from './sessionTreeModel';

export interface SessionRef {
  sessionId: string;
}

async function loadEntries(api: CoreApi): Promise<SessionEntry[]> {
  const workspaceId = api.workspace()?.workspaceId;
  if (!workspaceId) return [];
  return toSessionEntries(await api.session.list({ workspaceId }));
}

/** 정리한 서브 하나의 안내. 지운 브랜치는 끝 커밋에서 되살릴 수 있다. */
const receiptSentence = (r: SubReceipt): string =>
  (r.branch && r.sha
    ? sentence({ code: 'agent.deleted-restore', args: { name: r.name, command: `git checkout -b ${r.branch} ${r.sha}` } })
    : sentence({ code: 'agent.deleted', args: { name: r.name } })) ?? r.text;

export async function renameSessionCommand(api: CoreApi, ref?: SessionRef): Promise<void> {
  if (!ref?.sessionId) return;
  const session = (await loadEntries(api)).find((s) => s.sessionId === ref.sessionId);
  if (!session) return;
  const newName = await vscode.window.showInputBox({
    prompt: vscode.l10n.t('Session name'),
    value: session.name,
  });
  if (newName === undefined || !newName.trim()) return;
  try {
    await api.session.rename({ sessionId: session.sessionId, title: newName.trim() });
  } catch (err) {
    void vscode.window.showErrorMessage(
      vscode.l10n.t('Ergane: Couldn’t rename the session: {0}', err instanceof Error ? err.message : String(err)),
    );
  }
}

/** 세션을 고정하거나 푼다(spec/02 2.2절). */
export async function setPinnedCommand(api: CoreApi, sessionId: string, pinned: boolean): Promise<void> {
  try {
    await api.session.setPinned({ sessionId, pinned });
  } catch (err) {
    void vscode.window.showErrorMessage(
      vscode.l10n.t('Ergane: Couldn’t change the pin: {0}', err instanceof Error ? err.message : String(err)),
    );
  }
}

export async function deleteSessionCommand(api: CoreApi, ref?: SessionRef): Promise<void> {
  if (!ref?.sessionId) return;
  const all = await loadEntries(api);
  const session = all.find((s) => s.sessionId === ref.sessionId);
  if (!session) return;
  if (session.pinnedAt) {
    void vscode.window.showWarningMessage(vscode.l10n.t('A pinned session can’t be deleted. Unpin it first.'));
    return;
  }

  // 아래 서브가 있으면(메인, 오케스트레이터) 함께 지워지는 서브의 개수·이름을 낸다.
  const plan = planDeleteConfirm(rowKindOf(session, all), subsBelow(all, session.sessionId));
  let message: string;
  if (plan.kind === 'subsession' && plan.childCount === 0) {
    message = vscode.l10n.t(
      'Delete subagent "{0}"?',
      session.name,
    );
  } else if (plan.childCount === 0) {
    message = vscode.l10n.t('Delete session "{0}"?', session.name);
  } else if (plan.childCount === 1) {
    message = vscode.l10n.t(
      'Delete session "{0}"? Its subagent "{1}" will also be deleted.',
      session.name, plan.childNames[0],
    );
  } else {
    message = vscode.l10n.t(
      'Delete session "{0}"? Its {1} subagents ({2}) will also be deleted.',
      session.name, plan.childCount, plan.childNames.join(', '),
    );
  }

  const del = vscode.l10n.t('Delete');
  const answer = await vscode.window.showWarningMessage(
    message,
    // spec/02 2.1 — 하니스 쪽 대화 데이터까지 지워지므로 확인 창에 알린다.
    { modal: true, detail: vscode.l10n.t('The conversation stored in the harness is also deleted. This can’t be undone.') },
    del,
  );
  if (answer !== del) return;

  // 하니스 쪽 삭제와 서브 정리(worktree·브랜치)는 core가 한 번에 한다. 전부 되거나 전부 안 된다.
  try {
    const { receipts } = await api.session.delete({ sessionId: session.sessionId });
    // 영수증은 무엇이 사라졌고 어떻게 되살리는지를 담는다(강제로 지워도 커밋은 남는다). 격리를 쓴 서브만 알린다.
    const shown = receipts.filter((r) => r.isolated);
    if (shown.length > 0) {
      void vscode.window.showInformationMessage(shown.map(receiptSentence).join('\n'), { modal: false });
    }
  } catch (err) {
    const reason = err instanceof Error ? err.message : String(err);
    output.warn(`session delete failed — ${reason}`);
    void vscode.window.showErrorMessage(vscode.l10n.t('Ergane: Couldn’t delete the session: {0}', reason));
  }
}
