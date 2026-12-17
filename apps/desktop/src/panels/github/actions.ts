// GitHub 쪽(패널·PR 탭)이 같이 쓰는 동작. 화면 밖 효과(새 세션 열기, 탭 열기, 브랜치 옮기기)를 한곳에 둔다.
import { t } from '../../i18n';
import { toast } from '../../overlays';
import { errorText, openNewSession, openTab } from '../../state/store';
import { canSwitchBranch } from '../git/guard';
import { githubIssue, githubPrCheckout, type IssueDetail } from './api';

/** PR 탭의 id. 같은 폴더·같은 번호면 같은 탭이라 이미 열려 있으면 그 탭으로 초점만 옮긴다. */
export const prTabId = (cwd: string, number: number) => `pr:${cwd}:${number}`;

export interface PrTabData {
  cwd: string;
  number: number;
  /** 탭 제목용. PR을 읽으면 채운다. */
  title?: string;
}

export function openPrTab(workspacePath: string, cwd: string, number: number, title?: string): void {
  const data: PrTabData = { cwd, number, title };
  openTab(workspacePath, { id: prTabId(cwd, number), kind: 'pr', title: title ?? `#${number}`, data });
}

/** 새 세션의 첫 지시: 이슈 번호 · 제목, 빈 줄, 본문(없으면 제목 줄만). */
export function issuePrompt(issue: IssueDetail): string {
  const head = `#${issue.number} ${issue.title}`;
  const body = issue.body.trim();
  return body ? `${head}\n\n${body}` : head;
}

/** Start Working on Issue: 이슈를 읽어 새 세션 화면을 그 워크스페이스로 열고 입력 칸에 채운다. */
export async function startWorkingOnIssue(workspacePath: string, cwd: string, number: number): Promise<void> {
  let issue: IssueDetail;
  try {
    issue = await githubIssue(cwd, number);
  } catch (e) {
    void toast({ kind: 'error', message: t('github.issue.failed', [errorText(e)]) });
    return;
  }
  openNewSession({ workspacePath, prompt: issuePrompt(issue) });
}

const checkingOut = new Set<string>();

/**
 * PR 브랜치로 옮긴다. 6.6절의 브랜치 옮기기와 같은 조건(도는 세션 · 충돌 처리 중 · 커밋하지 않은 변경)에서 막고 이유를 알린다.
 * 옮겼으면 true.
 */
export async function checkoutPr(workspacePath: string, cwd: string, number: number): Promise<boolean> {
  const key = `${cwd}#${number}`;
  if (checkingOut.has(key)) return false;
  checkingOut.add(key);
  try {
    const guard = await canSwitchBranch(workspacePath, cwd);
    if (!guard.ok) {
      void toast({ kind: 'warn', message: guard.reason });
      return false;
    }
    try {
      await githubPrCheckout(cwd, number);
    } catch (e) {
      void toast({ kind: 'error', message: errorText(e) });
      return false;
    }
    void toast({ kind: 'info', message: t('github.checkout.done', [number]) });
    return true;
  } finally {
    checkingOut.delete(key);
  }
}
