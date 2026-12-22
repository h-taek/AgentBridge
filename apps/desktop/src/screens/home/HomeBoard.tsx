// 홈 화면 = 캐릭터 보드(spec/02 2.7·6.2절). 그리기는 packages/ui의 공용 보드가 하고, 이 부품은 core의 판을 받아 넘기고
// 보드가 보내는 동작을 core 요청과 앱 상태로 옮긴다. 판을 다시 받는 때는 board.changed·다시 붙을 때뿐이다(폴링 없음).
import { createEffect, createRoot, on as track, onCleanup, onMount } from 'solid-js';
import { mountBoard, type BoardMount } from '@agentbridge/ui/board';
import type { Board } from '@agentbridge/ui/protocol';
import { on, onReady, request } from '../../core/client';
import { t } from '../../i18n';
import { toast } from '../../overlays';
import { timeAgo } from '../../shell/sessionRows';
import { errorText, openWorkspace, state } from '../../state/store';
import { handleBoardPost, type HomeDeps } from './actions';
import { homeLayout, toBoardWindows } from './model';
import { workspaceName } from '../../shell/scratchpad';
import './home.css';

/**
 * 워크스페이스가 core에서 id를 받을 때까지 기다린다. 목록에서 빠졌으면(막힌 폴더 — store가 이미 알렸다) 조용히 false,
 * 시한이 지나면 알리고 false다.
 */
export function workspaceReady(path: string, timeoutMs = 10_000): Promise<boolean> {
  return new Promise((resolve) => {
    createRoot((dispose) => {
      const finish = (ok: boolean): void => {
        clearTimeout(timer);
        dispose();
        resolve(ok);
      };
      const timer = setTimeout(() => {
        void toast({ kind: 'error', message: t('home.openTimeout') });
        finish(false);
      }, timeoutMs);
      createEffect(() => {
        const w = state.workspaces.find((x) => x.path === path);
        if (!w) finish(false);
        else if (w.workspaceId) finish(true);
      });
    });
  });
}

const ago = (iso: string, now: number): string => {
  const a = timeAgo(iso, now);
  return t(`shell.time.${a.key}`, [a.n]);
};

/** @param topInset 위쪽 여백(px). 부르는 쪽이 정한다. */
export function HomeBoard(props: { topInset?: number }) {
  let el!: HTMLDivElement;

  onMount(() => {
    let board: Board | null = null;
    let loadSeq = 0;
    let now = Date.now();
    let mount: BoardMount | undefined;

    const draw = (): void => {
      if (!board || !mount) return;
      mount.update({
        windows: toBoardWindows(board, now, ago, workspaceName),
        cardSize: 'medium',
        hideHint: t('home.hideHint'),
      });
    };

    const load = async (): Promise<void> => {
      const seq = ++loadSeq;
      try {
        const next = await request('board.get', {});
        if (seq !== loadSeq) return; // 더 나중에 보낸 요청의 답이 이긴다
        board = next;
        now = Date.now();
        draw();
      } catch {
        // 연결이 끊겼으면 다시 붙을 때 새로 받는다.
      }
    };

    // mountBoard가 마운트 중에 동기로 post({ type: 'ready' })를 부르므로 deps가 먼저 있어야 한다.
    const deps: HomeDeps = {
      board: () => board,
      request: {
        open: (sessionId) => request('board.open', { sessionId }),
        setHidden: (sessionIds, hidden) => request('board.setHidden', { sessionIds, hidden }),
        renameSession: (sessionId, title) => request('session.rename', { sessionId, title }),
        renameWorkspace: (workspaceId, title) => request('workspace.rename', { workspaceId, title }),
      },
      hasWorkspace: (workspaceId) => state.workspaces.some((w) => w.workspaceId === workspaceId),
      // 카드가 열리기 전에 탭 화면으로 나가지 않는다 — 세션 탭이 열릴 때(session.reveal) 그때 나간다.
      openWorkspace: (path) => openWorkspace(path, { stay: true }),
      workspaceReady,
      restore: draw,
      fail: (e) => void toast({ kind: 'error', message: t('shell.action.failed', [errorText(e)]) }),
    };
    // 옆 패널을 여닫으면 열 수가 바뀐다(homeLayout). 보드는 붙일 때 배치를 정하므로 다시 붙이고 받아 둔 판을 그린다.
    const closedWidth = () => (state.left.open ? 0 : state.left.width) + (state.rightPanel.open ? 0 : state.rightPanel.width);
    createEffect(
      track(
        () => [state.left.open, state.rightPanel.open] as const,
        ([leftOpen, rightOpen]) => {
          mount?.dispose();
          mount = mountBoard(el, { post: (msg) => handleBoardPost(deps, msg), layout: homeLayout(leftOpen, rightOpen, closedWidth) });
          draw();
        },
      ),
    );

    // '몇 분 전' 표시는 시간이 가면 달라지므로 받아 둔 판으로 1분마다 다시 센다. core를 부르지 않는다.
    const tick = setInterval(() => {
      now = Date.now();
      draw();
    }, 60_000);
    // 언어를 바꾸면 숨김 칸 설명과 경과 시간 문구가 달라진다.
    createEffect(() => {
      t('home.hideHint');
      draw();
    });

    const offs = [on('board.changed', () => void load()), onReady(() => void load())];
    void load();

    onCleanup(() => {
      clearInterval(tick);
      offs.forEach((off) => off());
      loadSeq++;
      mount?.dispose();
    });
  });

  return (
    <div class="home-board-frame" style={{ 'padding-top': `${props.topInset ?? 0}px` }}>
      <div ref={el} class="home-board" data-probe="screen.home.board" />
    </div>
  );
}
