import { describe, expect, it, vi } from 'vitest';
vi.mock('../../../app_store/api', () => ({ readStore: vi.fn().mockResolvedValue(null), writeStore: vi.fn().mockResolvedValue(undefined) }));
import { answerApproval, approvalFor, approvedSites, checkApproval, noteNavigation, originOf, pickedOrigin, removeApprovedSite } from './approval';
import { writeStore } from '../../../app_store/api';

describe('사이트 승인', () => {
  it('기다림이 끝나도 상자는 남고 뒤늦게 항상 허용하면 저장과 삭제가 반영된다', async () => {
    const pending = checkApproval('tab-timeout', 's', 'https://timeout.example', false, Date.now() + 10);
    await expect(pending).rejects.toThrow('https://timeout.example 허용을 기다리다 시간이 다 됐다.');
    expect(approvalFor('tab-timeout')?.origin).toBe('https://timeout.example');
    answerApproval('tab-timeout', 'always');
    expect(approvedSites()).toContain('https://timeout.example');
    expect(writeStore).toHaveBeenCalledWith('browser-approved-sites', { sites: ['https://timeout.example'] });
    await removeApprovedSite('https://timeout.example');
    expect(approvedSites()).not.toContain('https://timeout.example');
  });
  it('시간 초과 뒤 같은 탭과 출처의 명령들이 기존 상자의 답을 함께 받는다', async () => {
    const first = checkApproval('tab-retry', 's', 'https://retry.example', false, Date.now() + 10);
    await expect(first).rejects.toThrow('https://retry.example 허용을 기다리다 시간이 다 됐다.');
    const second = checkApproval('tab-retry', 's', 'https://retry.example/a', false, Date.now() + 100);
    const third = checkApproval('tab-retry', 's', 'https://retry.example/b', false, Date.now() + 100);
    await Promise.resolve();
    answerApproval('tab-retry', 'once');
    await expect(Promise.all([second, third])).resolves.toEqual([undefined, undefined]);
    expect(approvalFor('tab-retry')).toBeUndefined();
  });
  it('출처를 구별하고 처음에는 기다리며 거부하면 명령을 거절한다', async () => {
    expect(originOf('https://Example.com:443/path')).toBe('https://example.com');
    expect(originOf('http://example.com:8080/x')).toBe('http://example.com:8080');
    const pending = checkApproval('tab-a', 's', 'https://example.com/path', false);
    await vi.waitFor(() => expect(approvalFor('tab-a')?.origin).toBe('https://example.com'));
    answerApproval('tab-a', 'deny');
    await expect(pending).rejects.toThrow('https://example.com는 사용자가 허용하지 않았다.');
  });
  it('로컬과 짚어 넘긴 출처는 묻지 않고, 떠나면 다시 묻는다', async () => {
    await checkApproval('tab-b', 's', 'http://localhost:3000', false);
    await checkApproval('tab-b', 's', 'http://127.0.0.1', false);
    await checkApproval('tab-b', 's', 'http://[::1]:3000', false);
    pickedOrigin('tab-b', 'https://picked.example/a');
    await checkApproval('tab-b', 's', 'https://picked.example/b', false);
    noteNavigation('tab-b', 'https://other.example');
    const pending = checkApproval('tab-b', 's', 'https://picked.example', false);
    await vi.waitFor(() => expect(approvalFor('tab-b')).toBeTruthy());
    answerApproval('tab-b', 'once');
    await pending;
    noteNavigation('tab-b', 'https://picked.example');
    noteNavigation('tab-b', 'https://other.example');
    const again = checkApproval('tab-b', 's', 'https://picked.example', false);
    await vi.waitFor(() => expect(approvalFor('tab-b')).toBeTruthy());
    answerApproval('tab-b', 'deny');
    await expect(again).rejects.toThrow('사용자가 허용하지 않았다');
  });
});
