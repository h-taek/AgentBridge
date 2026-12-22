// 홈 보드가 그릴 판을 만든다. 순수 함수라 core 연결도 화면도 모른다.
//
// 어느 세션이 카드가 되는지, 카드가 어느 순서로 놓이는지는 core의 board.get이 정한다(spec/03 5.3절).
// 여기서는 받은 판을 공용 보드(packages/ui)가 그릴 모양으로 옮기기만 한다. 익스텐션 boardModel과 같은 규칙이다.
import type { Board } from '@agentbridge/ui/protocol';
import { deviceOf } from '../../core/ref';
import type { BoardLayoutOption, BoardWindowData } from '@agentbridge/ui/board';

/** 한 화면에 카드 5열 × 4줄, 캐릭터 배율 4(spec/02 6.2절). 판 전체를 창 크기에 맞춰 키우고 줄인다. */
type GridLayout = Extract<BoardLayoutOption, { kind: 'grid' }>;
export const HOME_LAYOUT: GridLayout = { kind: 'grid', cols: 5, rows: 4, scale: 4 };

/**
 * 닫힌 옆 패널(왼쪽·오른쪽) 하나마다 한 열을 더한다: 둘 다 열림 5열, 하나 닫힘 6열, 둘 다 닫힘 7열. 줄은 늘 4줄.
 * 카드 크기는 두 패널이 다 열렸을 때의 5열 판으로 정한다(닫힌 패널 폭을 뺀 폭). 패널을 여닫아도 카드 크기가 같고,
 * 창 크기가 바뀌면 그 5열 판을 따라 바뀐다.
 * @param closedWidth 지금 닫혀 있는 패널들의 폭 합.
 */
export function homeLayout(leftOpen: boolean, rightOpen: boolean, closedWidth: () => number): GridLayout {
  return {
    ...HOME_LAYOUT,
    cols: 5 + (leftOpen ? 0 : 1) + (rightOpen ? 0 : 1),
    fit: { cols: HOME_LAYOUT.cols, width: (viewW) => viewW - closedWidth() },
  };
}

/**
 * @param ago 마지막 활동 시각 → '3분' 같은 표시.
 * @param name 워크스페이스 이름표('폴더 없음' 워크스페이스는 그 이름, spec/02 2.9절). 없으면 core의 제목 그대로.
 */
export function toBoardWindows(
  board: Board,
  now: number,
  ago: (iso: string, now: number) => string,
  name: (title: string, path: string) => string = (title) => title,
): BoardWindowData[] {
  return board.groups.map((g) => ({
    workspaceId: g.workspaceId,
    title: name(g.title, g.workspacePath),
    cards: g.cards.map((c) => ({
      sessionId: c.sessionId,
      name: c.title,
      model: c.harness,
      activity: c.running ? c.activity : 'idle',
      closed: !c.running,
      hidden: c.hidden,
      timeAgo: ago(c.lastActivityAt, now),
      host: deviceOf(g.workspacePath) || undefined,
    })),
  }));
}
