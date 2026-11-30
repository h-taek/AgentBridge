// 열린 창 덱이 그릴 판을 만든다 (0.10.0). 순수 함수라 vscode도 디스크도 모른다.
//
// 어느 세션이 카드가 되는지, 카드가 어느 순서로 놓이는지를 여기서 정한다. 읽기는 deckSource,
// 그리기는 덱 웹뷰 몫이다.

import type { SessionActivity, CliKind } from '@agentbridge/core';
import type { SessionMeta } from '../core/sessionRegistry';
import { rootSessions, childSessions } from './sessionTreeModel';
import { timeAgo } from './sessionsViewModel';

export interface DeckCardView {
  sessionId: string;
  sessionDir: string;
  name: string;
  model: CliKind;
  /** 원래 상태값이다. 닫힘 처리·부모 집계·값 바꿈을 거치지 않는다. */
  activity: SessionActivity;
  timeAgo: string;
}

export interface DeckWindowView {
  workspaceId: string;
  title: string;
  workspacePath: string;
  /** 그 창이 연 폴더 경로(창 표시에서). 다른 창 카드를 누르면 이 경로를 연다. */
  folderPath: string;
  isThisWindow: boolean;
  cards: DeckCardView[];
}

export interface DeckWindowInput {
  workspaceId: string;
  title: string;
  workspacePath: string;
  /** 창 표시가 적은 폴더 경로. 구버전 표시라 없으면 workspacePath를 쓴다. */
  folderPath?: string;
  /** 그 워크스페이스의 살아 있는 창 표시 pid들. */
  pids: number[];
  /** 그 워크스페이스의 창이 처음 열린 시각. 창 순서의 기준이다. */
  openedAt: number;
  /** 그 워크스페이스의 모든 세션. 왼쪽 목록과 같은 순서로 받는다. */
  sessions: SessionMeta[];
}

export interface DeckInput {
  windows: DeckWindowInput[];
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

export function buildDeck(input: DeckInput): DeckWindowView[] {
  const windows = input.windows
    .map((w, i) => ({ w, i }))
    .sort((a, b) => a.w.openedAt - b.w.openedAt || a.i - b.i)
    .map(({ w }) => w);

  const out: DeckWindowView[] = [];
  for (const w of windows) {
    const live = new Set(w.pids);
    const cards: DeckCardView[] = [];
    for (const s of treeOrder(w.sessions)) {
      if (!s.active) continue;
      const owner = input.ownerPidOf(w.workspaceId, s.sessionId);
      if (owner === undefined || !live.has(owner)) continue;
      cards.push({
        sessionId: s.sessionId,
        sessionDir: input.sessionDirOf(w.workspaceId, s.sessionId),
        name: s.name,
        model: s.model,
        activity: input.activityOf(w.workspaceId, s.sessionId),
        timeAgo: timeAgo(s.lastActiveAt, input.now),
      });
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
