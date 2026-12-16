// 보드가 보내는 것(카드 누르기·숨기기·이름 고치기)을 core 요청과 앱 상태로 옮긴다.
// 쓰는 쪽(Body)이 실제 core 연결과 store를 넘기고, 시험은 가짜를 넘긴다.
import type { Board } from '@agentbridge/ui/protocol';
import type { BoardPost } from '@agentbridge/ui/board';

export interface HomeDeps {
  /** 지금 받아 둔 판. 보드가 가리키는 카드가 아직 판에 있는지 본다. */
  board(): Board | null;
  request: {
    open(sessionId: string): Promise<unknown>;
    setHidden(sessionIds: string[], hidden: boolean): Promise<unknown>;
    renameSession(sessionId: string, title: string): Promise<unknown>;
    renameWorkspace(workspaceId: string, title: string): Promise<unknown>;
  };
  /** 이 앱이 연 워크스페이스인가. 경로는 심볼릭 링크 등으로 달라질 수 있어 core가 푼 workspaceId로 가린다. */
  hasWorkspace(workspaceId: string): boolean;
  openWorkspace(path: string): void;
  /** 워크스페이스가 core에서 id를 받을 때까지 기다린다. 막힌 폴더이거나 시한이 지나면 false. */
  workspaceReady(path: string): Promise<boolean>;
  /** 마지막으로 받은 판을 다시 그린다. 요청이 실패하면 보드가 먼저 바꿔 그린 것(숨김·이름)을 되돌린다. */
  restore(): void;
  fail(e: unknown): void;
}

/**
 * 카드를 누르면 core에 board.open을 보낸다. 데스크톱이 부르면 core가 늘 이 앱에 session.reveal을 보낸다(spec/03 7.3절).
 * 이 앱이 열지 않은 워크스페이스(닫힌 워크스페이스의 카드)면 reveal이 세션을 찾을 수 있게 먼저 워크스페이스를 연다.
 */
export async function openCard(deps: HomeDeps, workspaceId: string, sessionId: string): Promise<void> {
  const group = deps.board()?.groups.find((g) => g.workspaceId === workspaceId);
  // 지금 판에 없는 카드는 아무것도 하지 않는다.
  if (!group?.cards.some((c) => c.sessionId === sessionId)) return;
  if (!deps.hasWorkspace(group.workspaceId)) {
    deps.openWorkspace(group.workspacePath);
    if (!(await deps.workspaceReady(group.workspacePath))) return;
  }
  await deps.request.open(sessionId);
}

export function handleBoardPost(deps: HomeDeps, msg: BoardPost): void {
  const run = (p: Promise<unknown>): void => {
    p.catch((e: unknown) => {
      deps.fail(e);
      deps.restore();
    });
  };
  switch (msg.type) {
    case 'open':
      run(openCard(deps, msg.workspaceId, msg.sessionId));
      return;
    case 'hide':
      run(
        deps.request.setHidden(
          msg.cards.map((c) => c.sessionId),
          msg.hidden,
        ),
      );
      return;
    case 'renameSession':
      run(deps.request.renameSession(msg.sessionId, msg.name));
      return;
    case 'renameWorkspace':
      run(deps.request.renameWorkspace(msg.workspaceId, msg.name));
      return;
    case 'ready':
      return;
  }
}
