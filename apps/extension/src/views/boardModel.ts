// 보드 웹뷰가 그릴 판을 만든다. 순수 함수라 vscode도 core 연결도 모른다.
//
// 어느 세션이 카드가 되는지, 카드가 어느 순서로 놓이는지는 core의 board.get이 정한다(spec/03 5.3절).
// 여기서는 받은 판을 웹뷰가 그릴 모양으로 옮기기만 한다.

import type { Board, SessionActivity } from '@ergane/ui/protocol';
import type { CliKind } from '../shared/types';
import { workspaceTitle } from '@ergane/ui/scratchpad';
import { ENGLISH_RELATIVE_TIME, timeAgo, type RelativeTimeLabels } from './sessionsViewModel';

interface BoardCardView {
  sessionId: string;
  name: string;
  model: CliKind;
  /** 원래 상태값이다. 부모 집계·값 바꿈을 거치지 않는다. 닫힌 카드는 'idle'이다. */
  activity: SessionActivity;
  /** 하니스 프로세스가 돌지 않는다(닫힌 카드). */
  closed: boolean;
  /** 보드에서 숨긴 카드다. 웹뷰가 숨김 묶음으로 옮긴다. */
  hidden: boolean;
  timeAgo: string;
}

export interface BoardWindowView {
  workspaceId: string;
  title: string;
  workspacePath: string;
  /** 이 창이 연 워크스페이스다. */
  isThisWindow: boolean;
  cards: BoardCardView[];
}

/** `noFolder`: '폴더 없음' 워크스페이스(scratchpad)의 이름표(spec/02 2.9절). */
export function toBoardWindows(
  board: Board,
  thisWorkspaceId: string | undefined,
  now: number,
  noFolder?: { scratchpadPath: string | undefined; label: string },
  timeLabels: RelativeTimeLabels = ENGLISH_RELATIVE_TIME,
): BoardWindowView[] {
  return board.groups.map((g) => ({
    workspaceId: g.workspaceId,
    title: noFolder ? workspaceTitle(g.title, g.workspacePath, noFolder.scratchpadPath, noFolder.label) : g.title,
    workspacePath: g.workspacePath,
    isThisWindow: g.workspaceId === thisWorkspaceId,
    cards: g.cards.map((c) => ({
      sessionId: c.sessionId,
      name: c.title,
      model: c.harness,
      activity: c.running ? c.activity : 'idle',
      closed: !c.running,
      hidden: c.hidden,
      timeAgo: timeAgo(c.lastActivityAt, now, timeLabels),
    })),
  }));
}
