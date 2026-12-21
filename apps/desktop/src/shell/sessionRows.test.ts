// 왼쪽 목록 메인 줄의 상태 모으기(sessionRows.ts). 기대 순서는 spec/03 7.5절 활동 값과 같은 우선순위다.
import { describe, expect, it } from 'vitest';
import { aggregate } from './sessionRows';

describe('aggregate', () => {
  // 잡는 결함: 실패한 서브가 도는 서브에 가려 메인 줄에 안 보이거나, 새 core가 더한 모르는 값이 맨 앞으로 올라 다른 상태를 가린다.
  it('puts failed above running and below unknown, and an unknown value lowest', () => {
    expect(aggregate('running', ['failed'])).toBe('failed');
    expect(aggregate('failed', ['unknown'])).toBe('unknown');
    expect(aggregate('done', ['later' as never])).toBe('done');
  });
});
