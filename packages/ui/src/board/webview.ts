// VS Code 보드 웹뷰의 진입점. 익스텐션 번들과 따로 out/boardWebview.js(IIFE)와 out/boardWebview.css로 나가고
// boardView가 싣는다. 호스트(boardView)와 주고받는 메시지 모양은 그대로이고 그리기는 공용 mountBoard가 한다.
import { mountBoard, type BoardData, type BoardPost } from './index.ts';

declare function acquireVsCodeApi(): { postMessage(msg: unknown): void };

type HostMessage = { type: 'board' } & BoardData;

const vscode = acquireVsCodeApi();
const board = mountBoard(document.getElementById('board') as HTMLElement, {
  post: (msg: BoardPost) => vscode.postMessage(msg),
  layout: { kind: 'sidebar' },
});

window.addEventListener('message', (e: MessageEvent<HostMessage>) => {
  if (e.data?.type !== 'board') return;
  board.update({ windows: e.data.windows, cardSize: e.data.cardSize, hideHint: e.data.hideHint });
});
