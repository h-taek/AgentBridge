// 캐릭터 보드를 그리는 공용 코드(spec/02 2.7절). 익스텐션 보드 웹뷰(webview.ts)와 데스크톱 홈이 같이 쓴다.
// CSS(board.css)도 같이 묶여 나간다. 색 변수(--vscode-*)는 쓰는 쪽이 채운다.
import './board.css';

export { mountBoard, gridBase } from './board.ts';
export type {
  BoardCardData,
  BoardData,
  BoardLayoutOption,
  BoardMount,
  BoardPost,
  BoardWindowData,
} from './board.ts';
export type { CardSize } from './boardLayout.ts';
export type { SpriteHarness } from './boardSprites.ts';
