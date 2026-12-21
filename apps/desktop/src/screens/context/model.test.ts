// 컨텍스트 화면의 표시 계산(spec/02 6.5절 •2.1, •2.3). 기대값은 그 문장이다.
import { describe, expect, it } from 'vitest';
import type { Ir, IrSnapshotEntry } from '@agentbridge/ui/protocol';
import { irToMarkdown, olderSnapshots, shownSnapshots, type SummaryLabels } from './model';

const LABELS: SummaryLabels = {
  decisions: '결정',
  pending: '남은 일',
  files: '파일',
  commands: '명령',
  tests: '시험',
  blockers: '막힘',
  nextStep: '다음',
  exit: 'exit',
  fileStatus: { modified: '수정', created: '생성', deleted: '삭제', read: '읽음' },
  testStatus: { passed: '통과', failed: '실패', pending: '대기', skipped: '건너뜀' },
};

const ir = (over: Partial<Ir> = {}): Ir => ({
  contextId: 'c1',
  meta: { createdAt: '2026-12-01T00:00:00Z', updatedAt: '2026-12-02T01:02:00Z', lastModel: 'claude', workspacePath: '/ws/a' },
  intent: { goal: '그래프 색 확정' },
  decisions: [],
  files: [],
  commands: [],
  tests: [],
  pending: [],
  ...over,
});

const entry = (name: string): IrSnapshotEntry => ({ name, archivedAt: '2026-12-01T00:00:00Z', ir: ir(), turnCount: 3 });

describe('summary document', () => {
  // 잡는 결함: 비어 있는 절의 제목이 남아 빈 소제목이 보인다. 채워진 절만 제목과 불릿이 나와야 한다.
  it('leaves out the headings of empty sections', () => {
    const md = irToMarkdown(ir({ decisions: [{ topic: '색', choice: '파랑', rationale: '대비' }] }), LABELS);
    expect(md).toContain('## 결정 1');
    expect(md).not.toContain('남은 일');
    expect(md).not.toContain('파일');
    expect(md).not.toContain('명령');
    expect(md).not.toContain('시험');
  });

  // 잡는 결함: 새 core가 더한 파일 상태를 옛 화면이 'undefined'로 적는다(spec/03 2.2절 — 모르는 값은 받은 그대로).
  it('writes a file status it does not know as it came', () => {
    const md = irToMarkdown(ir({ files: [{ path: 'a.ts', status: 'renamed' as never }] }), LABELS);
    expect(md).toContain('`a.ts` — renamed');
  });
});

describe('snapshot list', () => {
  // 잡는 결함: IR이 없어 최신 스냅샷의 IR을 대신 보일 때, 그 스냅샷이 목록에도 또 나온다. 익스텐션처럼 뺀다.
  it('drops the newest snapshot when its IR is the one shown', () => {
    const snaps = [entry('c'), entry('b'), entry('a')];
    expect(olderSnapshots({ irSource: 'snapshot', snapshots: snaps }).map((x) => x.name)).toEqual(['b', 'a']);
    expect(olderSnapshots({ irSource: 'current', snapshots: snaps }).map((x) => x.name)).toEqual(['c', 'b', 'a']);
  });

  // 잡는 결함: 검색에서 최신 스냅샷을 골라 열면 목록에서 숨겨진 스냅샷이라 '스냅샷 없음'이 뜬다. 지정된 스냅샷은 숨김과 별개로 찾는다.
  it('brings the hidden newest snapshot back only when it is the one asked for', () => {
    const snaps = [entry('c'), entry('b'), entry('a')];
    const ctx = { irSource: 'snapshot', snapshots: snaps };
    expect(shownSnapshots(ctx, 'c').map((x) => x.name)).toEqual(['c', 'b', 'a']);
    expect(shownSnapshots(ctx, 'b').map((x) => x.name)).toEqual(['b', 'a']);
    expect(shownSnapshots(ctx, 'gone').map((x) => x.name)).toEqual(['b', 'a']);
    expect(shownSnapshots(ctx).map((x) => x.name)).toEqual(['b', 'a']);
  });
});
