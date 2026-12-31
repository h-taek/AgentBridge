// 백엔드 github 모듈(src-tauri/src/github)의 형 있는 감싸기. diff 탭(D6.2)도 `githubPrDiffOpen`을 쓴다.
// `cwd`는 패널이 보는 폴더(워크스페이스 폴더나 격리 서브의 worktree)다. 읽기는 모두 사용자의 `gh` 로그인으로 나간다.
// `repo`(`소유자/레포`)는 화면이 연 저장소다. 넘기면 백엔드가 지금 폴더의 원격과 비교해 다르면 거절한다(`repo-changed`) —
// 그 사이 origin이 바뀐 폴더에서 다른 저장소의 같은 번호 PR에 쓰지 않게 한다.
import { call } from '../../invoke';
import type { DiffOpened, DiffOptions } from '../git/api';

export interface RepoRef {
  host: string;
  owner: string;
  name: string;
}

/** `unreadable`: 검사 응답을 해석하지 못했다('없음'이 아니다 — 병합을 막는다). */
export type Checks = 'passed' | 'pending' | 'failed' | 'none' | 'unreadable';

/** `소유자/레포`. */
export const repoKey = (r: RepoRef): string => `${r.owner}/${r.name}`;

export interface PrItem {
  number: number;
  title: string;
  checks: Checks;
  draft: boolean;
  headRef: string;
  author: string;
}

export interface Label {
  name: string;
  /** 6자리 16진수(`#` 없음). */
  color: string;
}

export interface IssueItem {
  number: number;
  title: string;
  labels: Label[];
}

export interface Overview {
  repo: RepoRef;
  viewer: string;
  root: string;
  waiting: PrItem[];
  created: PrItem[];
  open: PrItem[];
  mine: IssueItem[];
  createdIssues: IssueItem[];
  /** 묶음마다 보인 건수 뒤에 실제로 더 있는지(한 건 더 읽어 안 값). */
  more: Record<GroupKey, boolean>;
}

/** `A` 새로 더함 · `M` 고침 · `D` 지움 · `R` 이름 바꿈. */
export interface PrFile {
  path: string;
  previousPath?: string;
  status: 'A' | 'M' | 'D' | 'R';
  additions: number;
  deletions: number;
}

export type ReviewerState = 'pending' | 'approved' | 'changes-requested' | 'commented' | 'dismissed';

export interface CheckItem {
  name: string;
  state: 'passed' | 'pending' | 'failed' | 'skipped';
  url?: string;
}

export interface TimelineEntry {
  id: string;
  kind: 'comment' | 'review' | 'inline';
  author: string;
  createdAt: string;
  body: string;
  /** 리뷰의 판정. */
  state?: ReviewerState;
  path?: string;
  line?: number;
}

export interface PrDetail {
  repo: RepoRef;
  viewer: string;
  root: string;
  number: number;
  title: string;
  state: 'open' | 'closed' | 'merged';
  draft: boolean;
  url: string;
  author: string;
  createdAt: string;
  body: string;
  base: string;
  head: string;
  /** 읽은 때의 head 커밋. 병합은 이 커밋일 때만 한다. */
  headSha: string;
  commits: number;
  additions: number;
  deletions: number;
  changedFiles: number;
  labels: Label[];
  reviewers: { name: string; state: ReviewerState }[];
  checks: Checks;
  checkItems: CheckItem[];
  mergeable: 'mergeable' | 'conflicting' | 'unknown';
  timeline: TimelineEntry[];
}

export type ReviewKind = 'comment' | 'approve' | 'request-changes';
export type MergeMethod = 'merge' | 'squash' | 'rebase';

export type GroupKey = 'waiting' | 'created' | 'open' | 'mine' | 'createdIssues';
/** 묶음 하나를 한 번에 읽는 건수이자 '더 보기'로 느는 단위. 백엔드의 `PAGE`와 같다. */
export const PAGE = 100;
/** 한 묶음이 볼 수 있는 최대 건수. 백엔드의 `MAX`와 같다. 이 뒤로 더 있어도 키울 수 없다. */
export const MAX = 1000;

export interface IssueDetail {
  number: number;
  title: string;
  body: string;
}

export const githubOverview = (cwd: string, limits: Partial<Record<GroupKey, number>> = {}, repo?: string) =>
  call<Overview>('github_overview', { cwd, repo: repo ?? null, limits });
/** '더 보기': 묶음 하나를 `limit`건까지 다시 읽는다. PR 묶음이면 `PrItem[]`, 이슈 묶음이면 `IssueItem[]`. */
export const githubGroup = (cwd: string, group: GroupKey, limit: number, repo?: string) =>
  call<{ items: PrItem[] | IssueItem[]; more: boolean }>('github_group', { cwd, repo: repo ?? null, group, limit });
export const githubIssue = (cwd: string, number: number, repo?: string) =>
  call<IssueDetail>('github_issue', { cwd, repo: repo ?? null, number });
export const githubPrFiles = (cwd: string, number: number, repo?: string) =>
  call<PrFile[]>('github_pr_files', { cwd, repo: repo ?? null, number });
export const githubPrDetail = (cwd: string, number: number, repo?: string) =>
  call<PrDetail>('github_pr_detail', { cwd, repo: repo ?? null, number });
/** diff 탭이 여는 비교(`git_diff_open`과 같은 답). 옛 쪽은 합치는 브랜치와의 공통 조상 시점이다. 크기 확인은 없다(GitHub이 100MB까지만 준다). */
export const githubPrDiffOpen = (cwd: string, number: number, path: string, repo: string | undefined, { known, follow }: DiffOptions) =>
  call<DiffOpened>('github_pr_diff_open', { cwd, repo: repo ?? null, number, path, known, follow });
export const githubPrCheckout = (cwd: string, number: number, repo?: string) =>
  call<void>('github_pr_checkout', { cwd, repo: repo ?? null, number });
export const githubPrReview = (cwd: string, number: number, kind: ReviewKind, body: string, repo?: string) =>
  call<void>('github_pr_review', { cwd, repo: repo ?? null, number, kind, body });
export const githubPrComment = (cwd: string, number: number, body: string, repo?: string) =>
  call<void>('github_pr_comment', { cwd, repo: repo ?? null, number, body });
export const githubMergeMethod = (cwd: string, repo?: string) =>
  call<MergeMethod>('github_merge_method', { cwd, repo: repo ?? null });
export const githubPrMerge = (cwd: string, number: number, method: MergeMethod, headSha: string, repo?: string) =>
  call<void>('github_pr_merge', { cwd, repo: repo ?? null, number, method, headSha });
