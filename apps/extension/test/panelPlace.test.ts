// 탭 자리 판정 — 닫기 취소 뒤 되살리기(spec/02 2.2절)와 한 칸 모으기·잠금·해제(2.8절).
import { strict as assert } from 'assert';
import {
  locate,
  pickGroup,
  planRestore,
  planUnlock,
  sameSpot,
  type GroupSnapshot,
  type Place,
} from '../src/views/panelPlace';

const chat = (label: string, active = false) => ({ label, chat: true, active });
const file = (label: string, active = false) => ({ label, chat: false, active, fileUri: `file:///${label}` });
const other = (label: string, active = false) => ({ label, chat: false, active });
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

  describe('pickGroup', () => {
    it('Ergane 탭만 있는 칸이 섞인 활성 칸보다 먼저이고 기존 칸은 잠그지 않는다', () => {
      const groups: GroupSnapshot[] = [
        { column: 1, active: true, tabs: [file('a.ts'), chat('s1', true)] },
        { column: 2, active: false, tabs: [chat('s2', true)] },
      ];
      assert.deepEqual(pickGroup(groups), { kind: 'join', column: 2, lock: false });
    });

    it('같은 등급의 칸이 여럿이면 초점 칸이 먼저이고 아니면 번호가 가장 작은 칸이다', () => {
      assert.deepEqual(
        pickGroup([
          { column: 2, active: false, tabs: [chat('s1')] },
          { column: 3, active: true, tabs: [chat('s2')] },
        ]),
        { kind: 'join', column: 3, lock: false },
      );
      assert.deepEqual(
        pickGroup([
          { column: 1, active: true, tabs: [file('a.ts', true)] },
          { column: 3, active: false, tabs: [chat('s2')] },
          { column: 2, active: false, tabs: [chat('s1')] },
        ]),
        { kind: 'join', column: 2, lock: false },
      );
      assert.deepEqual(
        pickGroup([
          { column: 2, active: false, tabs: [file('a.ts'), chat('s1')] },
          { column: 3, active: true, tabs: [file('b.ts'), chat('s2')] },
        ]),
        { kind: 'join', column: 3, lock: false },
      );
    });

    it('Ergane 탭이 없고 빈 칸 하나뿐이면 그 칸에 열고 잠근다', () => {
      assert.deepEqual(pickGroup([{ column: 1, active: true, tabs: [] }]), {
        kind: 'join',
        column: 1,
        lock: true,
      });
    });

    it('Ergane 탭이 없고 파일이 있거나 빈 칸이 여럿이면 새 칸을 만든다', () => {
      assert.deepEqual(pickGroup([{ column: 1, active: true, tabs: [file('a.ts', true)] }]), {
        kind: 'new',
        direction: 'right',
      });
      assert.deepEqual(
        pickGroup(
          [
            { column: 1, active: true, tabs: [] },
            { column: 2, active: false, tabs: [] },
          ],
          'down',
        ),
        { kind: 'new', direction: 'down' },
      );
    });
  });

  describe('planUnlock', () => {
    it('마지막 탭까지 닫혀 빈 칸 하나만 남으면 활성 칸의 잠금을 푼다', () => {
      assert.deepEqual(planUnlock([{ column: 1, active: true, tabs: [] }], 1), { kind: 'unlock-active' });
    });

    it('닫힌 칸에 파일 탭만 남고 모든 칸의 앞 탭이 파일이면 남은 파일 URI로 잠금을 푼다', () => {
      const groups: GroupSnapshot<string>[] = [
        { column: 1, active: true, tabs: [chat('s1', false), file('a.ts', true)] },
        { column: 2, active: false, tabs: [file('b.ts', false), file('c.ts', true)] },
      ];
      assert.deepEqual(planUnlock(groups, 2), { kind: 'unlock-uri', uri: 'file:///c.ts' });
    });

    it('닫힌 칸에 Ergane 탭이나 파일이 아닌 탭이 남아 있거나 다른 칸이 파일을 보이지 않으면 풀지 않는다', () => {
      // 닫힌 칸에 아직 다른 Ergane 탭이 남아 있다
      assert.deepEqual(
        planUnlock(
          [
            { column: 1, tabs: [file('a.ts', true)] },
            { column: 2, tabs: [file('b.ts', true), chat('s2', false)] },
          ],
          2,
        ),
        { kind: 'none' },
      );
      // 닫힌 칸에 파일이 아닌 탭(웹뷰·터미널 등)이 섞여 있다
      assert.deepEqual(
        planUnlock(
          [
            { column: 1, tabs: [file('a.ts', true)] },
            { column: 2, tabs: [file('b.ts', true), other('Settings', false)] },
          ],
          2,
        ),
        { kind: 'none' },
      );
      // 다른 칸의 앞 탭이 파일이 아니다(세션 탭이 앞이거나 빈 칸)
      assert.deepEqual(
        planUnlock(
          [
            { column: 1, tabs: [chat('s1', true)] },
            { column: 2, tabs: [file('b.ts', true)] },
          ],
          2,
        ),
        { kind: 'none' },
      );
      assert.deepEqual(
        planUnlock(
          [
            { column: 1, tabs: [] },
            { column: 2, tabs: [file('b.ts', true)] },
          ],
          2,
        ),
        { kind: 'none' },
      );
      // 닫힌 칸 자체가 이미 사라졌다
      assert.deepEqual(planUnlock([{ column: 1, tabs: [file('a.ts', true)] }], 2), { kind: 'none' });
    });
  });
});
