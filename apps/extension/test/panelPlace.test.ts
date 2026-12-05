// 0.8.0 spec/02 §2 — 닫기를 취소한 탭을 닫히기 직전 자리로 되살린다.
//
// 판정이 틀리면 취소를 골라도 탭이 엉뚱한 그룹에 합쳐지거나 넓이가 사라진다(research/02 §3).
import { strict as assert } from 'assert';
import {
  locate,
  pickTile,
  gridColumns,
  planRestore,
  sameSpot,
  PANE_MIN_COLS,
  PANE_MIN_ROWS,
  type GroupSnapshot,
  type Place,
} from '../src/views/panelPlace';

const chat = (label: string) => ({ label, chat: true });
const file = (label: string) => ({ label, chat: false });
const layout = { orientation: 0, groups: [{ size: 326 }, { size: 446 }, { size: 398 }] };

describe('panelPlace', () => {
  describe('locate', () => {
    it('그룹 안 순서는 채팅이 아닌 탭까지 센다', () => {
      const groups: GroupSnapshot[] = [
        { column: 1, tabs: [file('a.ts')] },
        { column: 2, tabs: [file('README.md'), chat('s1'), file('b.ts')] },
      ];
      assert.deepEqual(locate(groups, 's1'), { column: 2, index: 1, alone: false });
    });

    it('그룹의 유일한 탭이면 alone이다', () => {
      const groups: GroupSnapshot[] = [{ column: 3, tabs: [chat('s1')] }];
      assert.deepEqual(locate(groups, 's1'), { column: 3, index: 0, alone: true });
    });

    it('같은 제목이라도 채팅이 아닌 탭은 고르지 않는다', () => {
      const groups: GroupSnapshot[] = [{ column: 1, tabs: [file('s1')] }];
      assert.equal(locate(groups, 's1'), undefined);
    });
  });

  it('자리가 바뀌는 중에 읽은 값은 같은 자리로 보지 않는다', () => {
    assert.equal(sameSpot({ column: 2, index: 0, alone: true }, undefined), false);
    assert.equal(sameSpot({ column: 2, index: 0, alone: true }, { column: 3, index: 0, alone: true }), false);
    assert.equal(sameSpot({ column: 2, index: 1, alone: false }, { column: 2, index: 1, alone: false }), true);
  });

  describe('planRestore', () => {
    const place = (p: Partial<Place>): Place => ({ column: 2, index: 0, alone: true, layout, groupCount: 3, ...p });

    it('기록이 없으면 원래 규칙으로 연다', () => {
      assert.deepEqual(planRestore(undefined, 2), { kind: 'fallback' });
    });

    it('가운데 그룹이 사라졌으면 왼쪽 이웃의 오른쪽에 끼운다', () => {
      assert.deepEqual(planRestore(place({ column: 2 }), 2), {
        kind: 'insert', neighbor: 1, side: 'right', column: 2, layout,
      });
    });

    it('맨 왼쪽 그룹이 사라졌으면 첫 그룹의 왼쪽에 끼운다', () => {
      assert.deepEqual(planRestore(place({ column: 1 }), 2), {
        kind: 'insert', neighbor: 1, side: 'left', column: 1, layout,
      });
    });

    it('그룹이 남아 있으면 레이아웃을 건드리지 않고 같은 순서에 연다', () => {
      assert.deepEqual(planRestore(place({ column: 2, index: 1, alone: false }), 3), {
        kind: 'join', column: 2, index: 1,
      });
    });

    it('혼자였어도 빈 그룹이 남아 있으면 그 그룹에 연다', () => {
      // workbench.editor.closeEmptyGroups를 끈 사용자
      assert.deepEqual(planRestore(place({ column: 2 }), 3), { kind: 'join', column: 2, index: 0 });
    });

    it('포커스 명령이 없는 아홉째 그룹부터는 원래 규칙으로 연다', () => {
      assert.deepEqual(planRestore(place({ column: 9, groupCount: 9 }), 8), { kind: 'fallback' });
    });
  });
});

// 0.10.0 spec/04 §7 — 메인·서브 공통 바둑판 규칙. 빈 칸 → 오른쪽 세로줄(최소 폭까지) → 줄 수가
// 가장 적은 세로줄 중 맨 오른쪽 아래(최소 높이까지) → 맨 왼쪽 위에 겹치기.
describe('pickTile', () => {
  it('칸 최소 크기는 50열 × 30행이다', () => {
    assert.equal(PANE_MIN_COLS, 50);
    assert.equal(PANE_MIN_ROWS, 30);
  });

  it('1. 빈 칸이 있으면 그 칸에 연다 — 탭이 하나도 없을 때도', () => {
    assert.deepEqual(pickTile({ columns: [[1]], empty: [1] }), { kind: 'join', column: 1, empty: true });
    assert.deepEqual(pickTile({ columns: [[1], [2, 3]], empty: [3, 2] }, { column: 1, cols: 200, rows: 60 }), {
      kind: 'join', column: 2, empty: true,
    });
  });

  it('2. 크기를 모르면(AgentBridge 탭 없음) 맨 오른쪽 세로줄 오른쪽에 붙인다', () => {
    assert.deepEqual(pickTile({ columns: [[1]], empty: [] }), { kind: 'split', neighbor: 1, direction: 'right' });
    assert.deepEqual(pickTile({ columns: [[1], [2, 3]], empty: [] }), { kind: 'split', neighbor: 2, direction: 'right' });
  });

  it('3. 붙인 뒤에도 칸 폭이 50열 이상이면 오른쪽에 붙인다', () => {
    // 두 세로줄이 각 80열 → 전체 160 → 세 줄이면 53열
    assert.deepEqual(pickTile({ columns: [[1], [2]], empty: [] }, { column: 2, cols: 80, rows: 70 }), {
      kind: 'split', neighbor: 2, direction: 'right',
    });
  });

  it('4. 폭이 모자라면 줄 수가 가장 적은 세로줄 중 맨 오른쪽의 아래에 붙인다', () => {
    // 세 세로줄 각 50열 → 전체 150 → 네 줄이면 37열. 높이 70행 → 두 줄이면 35행
    const m = { column: 1, cols: 50, rows: 70 };
    assert.deepEqual(pickTile({ columns: [[1], [2], [3]], empty: [] }, m), { kind: 'split', neighbor: 3, direction: 'down' });
    // 오른쪽 세로줄이 이미 두 줄 → 그다음은 가운데 세로줄 아래(오른쪽에서 왼쪽으로)
    assert.deepEqual(pickTile({ columns: [[1], [2], [3, 4]], empty: [] }, m), { kind: 'split', neighbor: 2, direction: 'down' });
    assert.deepEqual(pickTile({ columns: [[1], [2, 3], [4, 5]], empty: [] }, m), { kind: 'split', neighbor: 1, direction: 'down' });
  });

  it('높이 판정은 잰 칸이 든 세로줄의 줄 수로 전체 높이를 어림한다', () => {
    // 잰 칸(4)이 두 줄짜리 세로줄에 있고 35행 → 전체 70행
    assert.deepEqual(
      pickTile({ columns: [[1], [2], [3, 4]], empty: [] }, { column: 4, cols: 50, rows: 35 }),
      { kind: 'split', neighbor: 2, direction: 'down' },
    );
  });

  it('5. 놓을 자리가 없으면 맨 왼쪽 위 칸에 겹친다', () => {
    // 모든 세로줄이 두 줄, 높이 70행 → 세 줄이면 23행
    const full = { columns: [[1, 2], [3, 4], [5, 6]], empty: [] };
    assert.deepEqual(pickTile(full, { column: 1, cols: 50, rows: 35 }), { kind: 'join', column: 1, empty: false });
  });

  it('칸이 8개면 더 나누지 않고 맨 왼쪽 위에 겹친다', () => {
    const eight = { columns: [[1, 2], [3, 4], [5, 6], [7, 8]], empty: [] };
    assert.deepEqual(pickTile(eight, { column: 1, cols: 200, rows: 200 }), { kind: 'join', column: 1, empty: false });
  });

  it('잰 칸을 바둑판에서 못 찾으면 크기를 모르는 것으로 본다', () => {
    assert.deepEqual(pickTile({ columns: [[1]], empty: [] }, { column: 5, cols: 10, rows: 10 }), {
      kind: 'split', neighbor: 1, direction: 'right',
    });
  });
});

describe('gridColumns', () => {
  it('가로 배치면 자식 하나가 세로줄 하나, 칸 번호는 깊이 우선 순서다', () => {
    const layout = { orientation: 0, groups: [{}, { groups: [{}, {}] }, {}] };
    assert.deepEqual(gridColumns(layout), [[1], [2, 3], [4]]);
  });
  it('세로 배치면 전체가 세로줄 하나다', () => {
    assert.deepEqual(gridColumns({ orientation: 1, groups: [{}, {}] }), [[1, 2]]);
  });
  it('레이아웃이 없으면 칸 하나다', () => {
    assert.deepEqual(gridColumns(undefined), [[1]]);
  });
});
