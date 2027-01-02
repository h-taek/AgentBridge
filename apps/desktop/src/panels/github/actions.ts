// GitHub 쪽(패널·PR 탭)이 같이 쓰는 동작. 화면 밖 효과(새 세션 열기, 탭 열기, 브랜치 옮기기)를 한곳에 둔다.
// `repo`(`소유자/레포`)는 화면이 연 저장소다. 모든 요청에 실어 보내, 그 사이 폴더의 origin이 바뀌었으면 백엔드가 거절한다.
import { t } from '../../i18n';
import { toast } from '../../overlays';
import { openNewSession, openTab } from '../../state/store';
import { gitStatus } from '../git/api';
import { confirmSwitch } from '../git/guard';
import { githubIssue, githubPrCheckout, type IssueDetail } from './api';
import { guideOf } from './guide';

/** PR 탭의 id. 같은 저장소·폴더·번호면 같은 탭이라 이미 열려 있으면 그 탭으로 초점만 옮긴다. */
export const prTabId = (cwd: string, number: number, repo?: string) => `pr:${repo ?? ''}:${cwd}:${number}`;

export interface PrTabData {
  cwd: string;
  number: number;
  /** 탭을 연 저장소(`소유자/레포`). 이 탭의 모든 읽기·쓰기가 이 저장소에만 나간다. 없으면 처음 읽을 때 고정한다. */
  repo?: string;
  /** 탭 제목용. PR을 읽으면 채운다. */
  title?: string;
}

export function openPrTab(workspacePath: string, cwd: string, number: number, repo?: string, title?: string): void {
  const data: PrTabData = { cwd, number, repo, title };
  openTab(workspacePath, { id: prTabId(cwd, number, repo), kind: 'pr', title: title ?? `#${number}`, data });
}

/** 새 세션의 첫 지시: 이슈 번호 · 제목, 빈 줄, 본문(없으면 제목 줄만). */
export function issuePrompt(issue: IssueDetail): string {
  const head = `#${issue.number} ${issue.title}`;
  const body = issue.body.trim();
  return body ? `${head}\n\n${body}` : head;
}

/** Start Working on Issue: 이슈를 읽어 새 세션 화면을 그 워크스페이스로 열고 입력 칸에 채운다. */
export async function startWorkingOnIssue(workspacePath: string, cwd: string, number: number, repo?: string): Promise<void> {
  let issue: IssueDetail;
  try {
    issue = await githubIssue(cwd, number, repo);
  } catch (e) {
    void toast({ kind: 'error', message: t('github.issue.failed', [guideOf(e).message]) });
    return;
  }
  openNewSession({ workspacePath, prompt: issuePrompt(issue) });
}

const checkingOut = new Set<string>();

/**
 * PR 브랜치로 옮긴다. 6.6절의 브랜치 옮기기처럼 작업 중인 세션이 있으면 먼저 묻는다. gh가 쓰는 `git checkout`은 `git switch`와
 * 달리 rebase · merge 도중에도 옮기므로 그때는 여기서 막는다.
 * 옮겼으면 true.
 */
export async function checkoutPr(cwd: string, number: number, repo?: string): Promise<boolean> {
  const key = `${cwd}#${number}`;
  if (checkingOut.has(key)) return false;
  checkingOut.add(key);
  try {
    try {
      if ((await gitStatus(cwd)).operation !== null) {
        void toast({ kind: 'warn', message: t('git.guard.conflict') });
        return false;
      }
      if (!(await confirmSwitch(cwd))) return false;
      await githubPrCheckout(cwd, number, repo);
    } catch (e) {
      void toast({ kind: 'error', message: guideOf(e).message });
      return false;
    }
    void toast({ kind: 'info', message: t('github.checkout.done', [number]) });
    return true;
  } finally {
    checkingOut.delete(key);
  }
}
