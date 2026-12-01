// 보드가 그릴 판을 만든다 (0.10.0). 순수 함수라 vscode도 디스크도 모른다.
//
// 어느 세션이 카드가 되는지, 카드가 어느 순서로 놓이는지를 여기서 정한다. 읽기는 boardSource,
// 그리기는 보드 웹뷰 몫이다.

import type { SessionActivity, CliKind } from '@agentbridge/core';
import type { SessionMeta } from '../core/sessionRegistry';
import { rootSessions, childSessions } from './sessionTreeModel';
import { timeAgo } from './sessionsViewModel';

export interface BoardCardView {
  sessionId: string;
  sessionDir: string;
  name: string;
  model: CliKind;
  /** 원래 상태값이다. 부모 집계·값 바꿈을 거치지 않는다. 닫힌 카드는 'idle'이다. */
  activity: SessionActivity;
  /** 탭이 닫혀 있다(열린 탭이 없거나 그 탭을 쥔 창이 없다). */
  closed: boolean;
  /** 보드에서 숨긴 카드다. 카드는 숨김과 상관없이 고르고, 웹뷰가 숨김 묶음으로 옮긴다. */
  hidden: boolean;
  timeAgo: string;
}

export interface BoardWindowView {
  workspaceId: string;
  title: string;
  workspacePath: string;
  /** 그 창이 연 폴더 경로(창 표시에서). 다른 창 카드를 누르면 이 경로를 연다. */
  folderPath: string;
  isThisWindow: boolean;
  cards: BoardCardView[];
}

export interface BoardWindowInput {
  workspaceId: string;
  title: string;
  workspacePath: string;
  /** 창 표시가 적은 폴더 경로. 구버전 표시라 없으면 workspacePath를 쓴다. */
  folderPath?: string;
  /** 그 워크스페이스의 살아 있는 창 표시 pid들. 창이 없으면 비어 있다. */
  pids: number[];
  /** 그 워크스페이스의 창이 처음 열린 시각. 창 순서의 기준이다. 창이 없으면 없다. */
  openedAt?: number;
  /** 그 워크스페이스의 모든 세션. 왼쪽 목록과 같은 순서로 받는다. */
  sessions: SessionMeta[];
}

export interface BoardInput {
  windows: BoardWindowInput[];
  ownerPidOf(workspaceId: string, sessionId: string): number | undefined;
  activityOf(workspaceId: string, sessionId: string): SessionActivity;
  sessionDirOf(workspaceId: string, sessionId: string): string;
  thisPid: number;
  now: number;
}

// 왼쪽 목록과 같은 트리 순서: 루트, 그 바로 뒤에 자식.
function treeOrder(sessions: SessionMeta[]): SessionMeta[] {
  const out: SessionMeta[] = [];
  for (const root of rootSessions(sessions)) {
    out.push(root);
    out.push(...childSessions(sessions, root.sessionId));
  }
  return out;
}

/**
 * 닫힌 세션이 보드에 남는 기간(ms). 마지막 대화가 이 안에 있는 닫힌 메인 세션만 카드가 된다 — 보드의
 * 닫힌 카드는 방금까지 하던 것을 다시 띄우는 자리다. 창이 닫힌 워크스페이스도 같다. 닫힌 서브는 메인이
 * 다루므로 올리지 않는다.
 */
export const BOARD_CLOSED_WINDOW_MS = 24 * 60 * 60 * 1000;

/**
 * 카드가 하나도 없는 워크스페이스에 남기는 마지막 카드의 기간(ms). 가장 최근 닫힌 메인 세션 하나가
 * 이 안이면 카드가 된다 — 워크스페이스가 보드에서 바로 사라지지 않게 한다.
 */
export const BOARD_LAST_CARD_WINDOW_MS = 14 * 24 * 60 * 60 * 1000;

// 그 워크스페이스에서 가장 최근 대화 시각(ms). 창이 없는 워크스페이스끼리의 순서 기준이다.
function lastActiveOf(w: BoardWindowInput): number {
  let last = -Infinity;
  for (const s of w.sessions) {
    const t = Date.parse(s.lastActiveAt);
    if (t > last) last = t;
  }
  return last;
}

// 창이 열린 순서로 놓고, 창이 없는 워크스페이스는 그 뒤에 최근 대화 순으로 놓는다.
function windowOrder(a: BoardWindowInput, b: BoardWindowInput): number {
  if (a.openedAt !== undefined && b.openedAt !== undefined) return a.openedAt - b.openedAt;
  if (a.openedAt !== undefined) return -1;
  if (b.openedAt !== undefined) return 1;
  return lastActiveOf(b) - lastActiveOf(a);
}

export function buildBoard(input: BoardInput): BoardWindowView[] {
  const windows = input.windows
    .map((w, i) => ({ w, i }))
    .sort((a, b) => windowOrder(a.w, b.w) || a.i - b.i)
    .map(({ w }) => w);

  const out: BoardWindowView[] = [];
  for (const w of windows) {
    const live = new Set(w.pids);
    const cards: BoardCardView[] = [];
    const toCard = (s: SessionMeta, closed: boolean): BoardCardView => ({
      sessionId: s.sessionId,
      sessionDir: input.sessionDirOf(w.workspaceId, s.sessionId),
      name: s.name,
      model: s.model,
      activity: closed ? 'idle' : input.activityOf(w.workspaceId, s.sessionId),
      closed,
      hidden: s.boardHiddenAt !== undefined,
      timeAgo: timeAgo(s.lastActiveAt, input.now),
    });
    // 기간 밖이라 빠진 닫힌 메인 세션 가운데 가장 최근 것. 카드가 하나도 없을 때 마지막 카드 후보다.
    let latestClosed: { s: SessionMeta; last: number } | undefined;
    for (const s of treeOrder(w.sessions)) {
      const owner = s.active ? input.ownerPidOf(w.workspaceId, s.sessionId) : undefined;
      const closed = owner === undefined || !live.has(owner);
      if (closed) {
        if (s.parentSessionId) continue;
        const last = Date.parse(s.lastActiveAt);
        if (!(input.now - last <= BOARD_CLOSED_WINDOW_MS)) {
          if (!latestClosed || last > latestClosed.last) latestClosed = { s, last };
          continue;
        }
      }
      cards.push(toCard(s, closed));
    }
    if (cards.length === 0 && latestClosed && input.now - latestClosed.last <= BOARD_LAST_CARD_WINDOW_MS) {
      cards.push(toCard(latestClosed.s, true));
    }
    if (cards.length === 0) continue;
    out.push({
      workspaceId: w.workspaceId,
      title: w.title,
      workspacePath: w.workspacePath,
      folderPath: w.folderPath || w.workspacePath,
      isThisWindow: live.has(input.thisPid),
      cards,
    });
  }
  return out;
}
