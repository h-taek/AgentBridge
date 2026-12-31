import { describe, expect, it } from 'vitest';
import { formatConsole, formatNetwork } from './format';

describe('record formatting', () => {
  // 잡는 결함: 필터와 기본 개수 제한이 적용되지 않는다.
  it('filters console and limits the latest 100 records', () => {
    const records = Array.from({ length: 101 }, (_, i) => ({ kind: 'console' as const, t: 0, level: 'error', source: 'x:1:2', text: `entry ${i}` }));
    expect(formatConsole(records).split('\n')).toHaveLength(100);
    expect(formatConsole(records, { pattern: 'entry 100', errors: true })).toContain('entry 100');
    expect(formatConsole(records, { pattern: 'absent' })).toBe('기록이 없다.');
  });
  // 잡는 결함: 네트워크 주소 거르기와 빈 결과 처리가 빠진다.
  it('filters network addresses and reports empty output', () => {
    const records = [{ kind: 'net' as const, t: 0, url: 'https://example.com', type: 'fetch', method: 'GET', status: 200 }];
    expect(formatNetwork(records, { url: 'example' })).toContain('GET 200');
    expect(formatNetwork(records, { url: 'missing' })).toBe('기록이 없다.');
  });
});
