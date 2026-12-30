// diff 탭 줄의 자리. 줄은 모두 같은 높이이고, 묶음 머리와 메모 칸만 다르다.
import type { Layout } from '../../ui/virtual';

/** 묶음 머리의 높이(diff.css의 .dt-hunk). */
export const HUNK_HEIGHT = 24;

export class DiffLayout implements Layout {
  readonly total: number;

  /** `note`: 메모 칸이 아래에 열린 줄과 그 칸의 높이. */
  constructor(
    readonly count: number,
    private readonly hunks: readonly number[],
    private readonly line: number,
    private readonly note: { row: number; height: number } | null,
  ) {
    this.total = this.topOf(count);
  }

  topOf(i: number): number {
    // `i`보다 앞에 있는 묶음 머리의 수.
    let [low, high] = [0, this.hunks.length];
    while (low < high) {
      const mid = (low + high) >> 1;
      if (this.hunks[mid] < i) low = mid + 1;
      else high = mid;
    }
    return i * this.line + low * (HUNK_HEIGHT - this.line) + (this.note && i > this.note.row ? this.note.height : 0);
  }

  at(y: number): number {
    let [low, high] = [0, this.count];
    while (high - low > 1) {
      const mid = Math.floor((low + high) / 2);
      if (this.topOf(mid) <= y) low = mid;
      else high = mid;
    }
    return low;
  }
}
