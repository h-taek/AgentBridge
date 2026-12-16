// 홈 보드가 그릴 판을 만든다. 순수 함수라 core 연결도 화면도 모른다.
//
// 어느 세션이 카드가 되는지, 카드가 어느 순서로 놓이는지는 core의 board.get이 정한다(spec/03 5.3절).
// 여기서는 받은 판을 공용 보드(packages/ui)가 그릴 모양으로 옮기기만 한다. 익스텐션 boardModel과 같은 규칙이다.
import type { Board } from '@agentbridge/ui/protocol';
import type { BoardLayoutOption, BoardWindowData } from '@agentbridge/ui/board';

/** 한 화면에 카드 5열 × 4줄, 캐릭터 배율 4(spec/02 6.2절). 판 전체를 창 크기에 맞춰 키우고 줄인다. */
export const HOME_LAYOUT: BoardLayoutOption = { kind: 'grid', cols: 5, rows: 4, scale: 4 };

/** @param ago 마지막 활동 시각 → '3분' 같은 표시. */
export function toBoardWindows(board: Board, now: number, ago: (iso: string, now: number) => string): BoardWindowData[] {
  return board.groups.map((g) => ({
    workspaceId: g.workspaceId,
    title: g.title,
    cards: g.cards.map((c) => ({
      sessionId: c.sessionId,
      name: c.title,
      model: c.harness,
      activity: c.running ? c.activity : 'idle',
      closed: !c.running,
      hidden: c.hidden,
      timeAgo: ago(c.lastActivityAt, now),
    })),
  }));
}
