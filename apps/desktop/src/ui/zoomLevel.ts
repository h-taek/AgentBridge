// 지금 화면 배율. 배율을 거는 곳(shell/zoom.ts)과 배율만큼 좌표를 바꿔야 하는 곳(브라우저 탭)이 함께 읽는다.
import { createSignal } from 'solid-js';

export const [zoom, setZoomLevel] = createSignal(1);
