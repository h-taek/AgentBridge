// 백엔드 github 모듈(src-tauri/src/github)의 형 있는 감싸기. diff 탭(D6.2)도 `githubPrFileVersions`를 쓴다.
// `cwd`는 패널이 보는 폴더(워크스페이스 폴더나 격리 서브의 worktree)다. 읽기는 모두 사용자의 `gh` 로그인으로 나간다.
import { call } from '../../invoke';
import type { FileVersions } from '../git/api';

export interface RepoRef {
  host: string;
  owner: string;
  name: string;
}

export type Checks = 'passed' | 'pending' | 'failed' | 'none';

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

export const githubOverview = (cwd: string) => call<Overview>('github_overview', { cwd });
export interface IssueDetail {
  number: number;
  title: string;
  body: string;
}

export const githubIssue = (cwd: string, number: number) => call<IssueDetail>('github_issue', { cwd, number });
export const githubPrFiles = (cwd: string, number: number) => call<PrFile[]>('github_pr_files', { cwd, number });
export const githubPrDetail = (cwd: string, number: number) => call<PrDetail>('github_pr_detail', { cwd, number });
/** diff 탭이 받는 두 쪽(`git_file_versions`와 같은 모양). 옛 쪽은 합치는 브랜치와의 공통 조상 시점이다. */
export const githubPrFileVersions = (cwd: string, number: number, path: string) =>
  call<FileVersions>('github_pr_file_versions', { cwd, number, path });
export const githubPrCheckout = (cwd: string, number: number) => call<void>('github_pr_checkout', { cwd, number });
export const githubPrReview = (cwd: string, number: number, kind: ReviewKind, body: string) =>
  call<void>('github_pr_review', { cwd, number, kind, body });
export const githubPrComment = (cwd: string, number: number, body: string) =>
  call<void>('github_pr_comment', { cwd, number, body });
export const githubMergeMethod = (cwd: string) => call<MergeMethod>('github_merge_method', { cwd });
export const githubPrMerge = (cwd: string, number: number, method: MergeMethod) =>
  call<void>('github_pr_merge', { cwd, number, method });
