// 첨부 화면의 4열 배치(spec/02 6.5절, 목업 12): 카드 폭은 같고 높이는 원본 비율. 최근 것부터 가장 짧은 열(같으면 왼쪽)에 놓는다.
import { mediaKind } from '../../tabs/editor/media';

export const COLUMNS = 4;
export const GAP = 12;
/** 그림 · 영상이 아닌 파일의 칸 높이. */
export const TILE_HEIGHT = 132;

/** 카드에 그 그림 · 영상을 그대로 보이는 종류. 그 밖은 아이콘 칸이다. */
export function cardKind(path: string): 'image' | 'video' | 'tile' {
  const k = mediaKind(path);
  return k === 'image' || k === 'video' ? k : 'tile';
}

/** 카드 높이: 비율(가로/세로)이 있으면 폭에 맞춘 높이, 없으면 칸 높이. */
export function cardHeight(width: number, ratio: number | null): number {
  return ratio ? width / ratio : TILE_HEIGHT;
}

/** 높이를 차례로 가장 짧은 열에 놓은 열별 번호. */
export function placeColumns(heights: readonly number[], columns = COLUMNS, gap = GAP): number[][] {
  const cols = Array.from({ length: columns }, () => [] as number[]);
  const lengths = new Array<number>(columns).fill(0);
  heights.forEach((h, i) => {
    let best = 0;
    for (let c = 1; c < columns; c++) if (lengths[c] < lengths[best]) best = c;
    lengths[best] += (cols[best].length > 0 ? gap : 0) + h;
    cols[best].push(i);
  });
  return cols;
}
