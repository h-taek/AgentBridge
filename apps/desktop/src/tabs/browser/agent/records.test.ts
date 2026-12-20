import { describe, expect, it } from 'vitest';
import { pushRecord, recordsOf, resetRecords } from './records';

describe('브라우저 기록', () => {
  it('탭마다 최근 1000개 기록만 남긴다', () => {
    const tabId = 'records-limit-test';
    resetRecords(tabId);
    for (let i = 0; i < 1001; i++) pushRecord(tabId, { kind: 'console', t: i, level: 'log', source: 'test', text: `${i}` });
    const records = recordsOf(tabId);
    expect(records).toHaveLength(1000);
    expect(records[0]).toMatchObject({ text: '1' });
    expect(records.at(-1)).toMatchObject({ text: '1000' });
    resetRecords(tabId);
  });
});
