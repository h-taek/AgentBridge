import { describe, expect, it } from 'vitest';
import { badgeCount } from '../badge';

describe('Git 배지 수', () => {
  it('999까지는 그대로, 1000부터는 천 단위를 버려 K로 쓴다', () => {
    expect(badgeCount(999)).toBe('999');
    expect(badgeCount(1000)).toBe('1K');
    expect(badgeCount(1_999)).toBe('1K');
  });
});
