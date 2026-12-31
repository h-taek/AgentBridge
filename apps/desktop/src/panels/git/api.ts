// 백엔드 git 모듈(src-tauri/src/git)의 형 있는 감싸기. diff 탭(D6.2)도 `gitDiffOpen`을 쓴다.
// 경로는 모두 저장소 맨 위 기준 '/' 구분이다. `cwd`는 패널이 보는 폴더(워크스페이스 폴더나 격리 서브의 worktree)다.
import { Channel } from '@tauri-apps/api/core';
import { AppError, call } from '../../invoke';
import { deviceOf, LOCAL, wrapIn, type Device } from '../../core/ref';

/** `M` 고침 · `A` 새로 더함 · `D` 지움 · `R` 이름 바꿈 · `C` 복사 · `T` 종류 바뀜 · `U` 추적하지 않는 새 파일 · `!` 충돌. */
export type ChangeStatus = 'M' | 'A' | 'D' | 'R' | 'C' | 'T' | 'U' | '!';

export interface Change {
  path: string;
  origPath?: string;
  status: ChangeStatus;
  /** 이진이거나 못 센 파일은 없다. */
  added?: number;
  deleted?: number;
}

export interface GitBranch {
  /** 분리된 HEAD면 null. */
  head: string | null;
  /** 아직 커밋이 없으면 null. */
  oid: string | null;
  upstream: string | null;
  ahead: number;
  behind: number;
}

export interface GitStatus {
  root: string;
  /** 상태를 읽은 폴더가 root에서 안쪽으로 얼마나 들어가는지(`pkg/`). 맨 위면 빈 글자. 링크로 닿은 폴더도 실제 위치다. */
  prefix: string;
  branch: GitBranch;
  staged: Change[];
  changes: Change[];
  /** 진행 중인 작업. */
  operation: 'merge' | 'rebase' | 'cherry-pick' | 'revert' | null;
  /** 병합이 안 된(충돌) 파일 수. */
  conflicts: number;
  /** 무시 패턴에 걸린 경로(root 기준). 폴더는 `/`로 끝나고 그 아래가 모두 무시된다. */
  ignored: string[];
}

export interface CommitRef {
  name: string;
  /** 지금 브랜치(분리된 HEAD면 이름 `HEAD`) · 그 원격 짝 · 다른 지역 브랜치 · 다른 원격 브랜치. */
  kind: 'head' | 'upstream' | 'local' | 'remote';
}

export interface Commit {
  sha: string;
  shortSha: string;
  parents: string[];
  subject: string;
  refs: CommitRef[];
}

/** 그래프 호버의 커밋 정보(git_commit_detail). date는 ISO 8601. webUrl은 origin이 GitHub일 때만. */
export interface CommitDetail {
  author: string;
  email: string;
  date: string;
  message: string;
  files: number;
  insertions: number;
  deletions: number;
  webUrl: string | null;
}

export interface GitGraph {
  commits: Commit[];
  hasMore: boolean;
}

export type CommitMode = 'commit' | 'commit-push' | 'commit-sync' | 'amend' | 'amend-push';

export interface LocalBranch {
  name: string;
  sha: string;
  upstream: string | null;
  /** 다른 worktree에 체크아웃돼 있으면 그 폴더. */
  worktree: string | null;
}

export interface Branches {
  current: string | null;
  local: LocalBranch[];
  remote: { name: string; sha: string }[];
}

export type DiffSide = 'worktree' | 'staged' | 'commit';

/** 다시 읽을 때 따라갈 줄(고른 범위의 두 끝): 그 줄과 앞뒤 두 줄의 글. */
export interface DiffFollow {
  side: 'old' | 'new';
  marks: { changed: boolean; text: string; before: string[]; after: string[] }[];
}

export interface DiffOptions {
  /** 큰 파일 확인 기준(500MiB)을 넘어도 연다. */
  force: boolean;
  /** 화면이 그린 `stamp`. 그대로면 `unchanged`만 온다. */
  known: string | null;
  follow: DiffFollow | null;
}

/** diff 탭이 여는 비교. 안내만 할 것이면 `binary` · `tooLarge`(확인을 기다린다) · `noMemory`이고 `changes`가 없다. */
export interface DiffOpened {
  /** 저장소 맨 위 절대 경로. */
  root: string;
  stamp: string;
  unchanged?: boolean;
  binary?: boolean;
  tooLarge?: boolean;
  noMemory?: boolean;
  /** 바뀐 자리(tabs/diff/rows.ts의 `parseChanges`). */
  changes?: string;
  old?: { lines: number; noEol: boolean };
  new?: { lines: number; noEol: boolean };
  /** 바뀐 자리 둘레의 글. 많으면 null이고 `id`로 묻는다. */
  texts?: Record<'old' | 'new', [number, string[]][]> | null;
  id?: number;
  /** `follow`의 줄들이 지금 몇 번째 줄인가. 못 찾으면 null이다. */
  marks?: (number | null)[];
}

export const gitStatus = (cwd: string) => call<GitStatus>('git_status', { cwd });
/** 작업 트리 맨 위 폴더(링크를 푼 실제 경로). 상태를 읽지 않는 가벼운 명령이다. 저장소가 아니면 오류. */
export const gitToplevel = (cwd: string) => call<string>('git_toplevel', { cwd });
export const gitGraph = (cwd: string, skip: number, limit: number) => call<GitGraph>('git_graph', { cwd, skip, limit });
export const gitCommitDetail = (cwd: string, sha: string) => call<CommitDetail>('git_commit_detail', { cwd, sha });
/** 커밋 작성자의 GitHub 프로필 사진 주소(없으면 null). */
export const githubCommitAvatar = (cwd: string, sha: string) => call<string | null>('github_commit_avatar', { cwd, sha });
export const gitCommitFiles = (cwd: string, sha: string) => call<Change[]>('git_commit_files', { cwd, sha });
export const gitDiffOpen = (cwd: string, path: string, source: DiffSide, sha: string | undefined, options: DiffOptions) =>
  call<DiffOpened>('git_diff_open', { cwd, path, source, sha: sha ?? null, ...options });
/** 열린 비교의 한쪽에서 `from`(1부터)부터 `count`줄. `whole`이 아니면 아주 긴 줄은 잘려 온다. PR의 비교도 여기서 묻는다. */
export const gitDiffLines = (cwd: string, id: number, side: 'old' | 'new', from: number, count: number, whole: boolean) =>
  call<string[]>('git_diff_lines', { id, side, from, count, whole }, deviceOf(cwd));
export const gitDiffClose = (cwd: string, id: number) => call<void>('git_diff_close', { id }, deviceOf(cwd));
/** `paths`가 null이면 전부. */
export const gitStage = (cwd: string, paths: string[] | null) => call<void>('git_stage', { cwd, paths });
export const gitUnstage = (cwd: string, paths: string[] | null) => call<void>('git_unstage', { cwd, paths });
export const gitCommit = (cwd: string, message: string, mode: CommitMode) =>
  call<{ sha: string }>('git_commit', { cwd, message, mode });
/** 지금 브랜치를 푸시한다. 상류가 없으면 `origin`(없으면 첫 원격)에 같은 이름으로 올리고 상류로 삼는다. */
export const gitPush = (cwd: string) => call<void>('git_push', { cwd });
export const gitBranches = (cwd: string) => call<Branches>('git_branches', { cwd });
export const gitSwitch = (cwd: string, kind: 'local' | 'remote' | 'new', name: string) =>
  call<void>('git_switch', { cwd, kind, name });

// ─── 저장소 감시 ───
// 기기마다 지켜볼 저장소 목록을 통째로 건다. 바뀌면 `{ cwd }`가 온다.

const listeners = new Set<(cwd: string) => void>();
const subscribed = new Map<Device, Promise<void>>();

/** 감시 알림을 한 번 흘린다(원격에 다시 붙어 끊긴 동안의 변경을 모를 때도 부른다). */
export function gitChanged(cwd: string): void {
  for (const fn of [...listeners]) fn(cwd);
}

function ensureSubscribed(device: Device): Promise<void> {
  let s = subscribed.get(device);
  if (!s) {
    s = (async () => {
      const channel = new Channel<{ cwd: string }>();
      channel.onmessage = (m) => gitChanged(wrapIn(device, m).cwd);
      await call<void>('git_subscribe', { channel }, device);
    })().catch((e) => {
      subscribed.delete(device);
      throw e;
    });
    subscribed.set(device, s);
  }
  return s;
}

/** 끊긴 기기의 구독은 사라졌다. 다음 감시가 새로 건다. */
export const forgetSubscription = (device: Device): void => void subscribed.delete(device);

/** 감시 알림을 듣는다. 돌려받은 함수로 그만 듣는다. */
export function onGitChanged(fn: (cwd: string) => void): () => void {
  listeners.add(fn);
  void ensureSubscribed(LOCAL).catch(() => undefined);
  return () => listeners.delete(fn);
}

/** 감시할 저장소 하나. `workTree`: 작업 트리의 파일 변경도 본다(D4 파일 감시가 못 보는 폴더 — 열린 워크스페이스 뿌리 밖). */
export interface WatchItem {
  cwd: string;
  workTree: boolean;
}

/** 그 기기에서 감시할 저장소 전부를 정한다. 빠진 것은 풀린다. 직접 부르지 말고 `acquireWatch`(watcher.ts)를 쓴다. */
export async function gitWatchSet(items: WatchItem[], device: Device = LOCAL): Promise<void> {
  await ensureSubscribed(device);
  await call<void>('git_watch_set', { items }, device);
}

/** 저장소가 아니라는 오류인지. */
export function isNotRepo(e: unknown): boolean {
  return e instanceof AppError && e.kind === 'invalid' && (e.data as { reason?: string } | undefined)?.reason === 'not-a-repo';
}
