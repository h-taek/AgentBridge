// 탭 웹뷰 자리 구멍과 흐림 판 조각(spec/03 데스크톱 절). 기대값은 손으로 구한 좌표다.
import { describe, expect, it, vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({ invoke: async () => undefined }));
vi.mock('../../overlays', () => ({ overlayOpen: () => false }));

const { glassPieces, holePath } = await import('./layer');

describe('holePath', () => {
  // 잡는 결함: 가운데 면(.stage)의 구멍을 창 좌표 그대로 그려 웹뷰와 어긋난 자리가 뚫리거나(웹뷰 일부가 앱 바탕에 덮인다), 상자 밖
  // 구멍까지 넣는다. 구멍은 상자 왼쪽 위 기준이고 아래 두 모서리만 둥글다(웹뷰가 그렇다).
  it('cuts holes relative to the box and leaves boxes without a hole alone', () => {
    const hole = { x: 300, y: 140, width: 400, height: 200, radius: 10 };
    expect(holePath({ x: 260, y: 100, width: 1000, height: 800 }, [hole])).toBe(
      "path(evenodd, 'M0 0H1000V800H0Z M40 40H440V230A10 10 0 0 1 430 240H50A10 10 0 0 1 40 230Z')",
    );
    expect(holePath({ x: 0, y: 0, width: 200, height: 100 }, [hole])).toBe('none');
  });
});

describe('glassPieces', () => {
  // 잡는 결함: 흐림 판을 면 전체 크기로 깔아 웹뷰 밖(앱 바탕 위)까지 어둡게 하거나, 웹뷰 가장자리에서 잘린 조각의 모서리까지 둥글려
  // 판과 면 사이에 틈이 보인다. 잘린 조각은 면 자신의 모서리만 둥글린다.
  it('clips the face to the webview and rounds only the face corners', () => {
    const hole = { x: 300, y: 100, width: 600, height: 500, radius: 10 };
    const face = { x: 200, y: 150, width: 400, height: 300 };
    expect(glassPieces(face, 12, [hole])).toEqual([{ x: 300, y: 150, width: 300, height: 300, radius: 12, corners: 2 | 8 }]);
    expect(glassPieces({ x: 950, y: 150, width: 100, height: 50 }, 12, [hole])).toEqual([]);
  });
});
