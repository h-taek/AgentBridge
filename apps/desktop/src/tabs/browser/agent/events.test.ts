import { expect, it, vi } from 'vitest';

const f = vi.hoisted(() => ({ on: vi.fn(), request: vi.fn(), execute: vi.fn() }));
vi.mock('../../../core/client', () => ({ on: f.on, request: f.request }));
vi.mock('./command', () => ({ execute: f.execute }));
vi.mock('./ownersStore', () => ({ loadOwners: () => Promise.resolve() }));
import { startBrowserAgentEvents } from './events';

// 잡는 결함: 성공·사용법·예외 출력 뒤에 셸 프롬프트가 붙거나 이미 있는 줄바꿈을 하나 더 붙인다.
it('비어 있지 않은 결과만 줄바꿈으로 끝내어 core에 보낸다', async () => {
  f.request.mockResolvedValue({});
  startBrowserAgentEvents();
  const handler = f.on.mock.calls[0][1] as (p: { requestId: string }) => void;
  f.execute.mockResolvedValueOnce({ exitCode: 0, stdout: 't1', stderr: '' })
    .mockResolvedValueOnce({ exitCode: 2, stdout: '', stderr: '사용법\n' })
    .mockRejectedValueOnce(new Error('실패'));
  handler({ requestId: 'a' });
  handler({ requestId: 'b' });
  handler({ requestId: 'c' });
  await vi.waitFor(() => expect(f.request).toHaveBeenCalledTimes(3));
  expect(f.request).toHaveBeenCalledWith('browser.result', { requestId: 'a', exitCode: 0, stdout: 't1\n', stderr: '' }, undefined);
  expect(f.request).toHaveBeenCalledWith('browser.result', { requestId: 'b', exitCode: 2, stdout: '', stderr: '사용법\n' }, undefined);
  expect(f.request).toHaveBeenCalledWith('browser.result', { requestId: 'c', exitCode: 1, stdout: '', stderr: 'ergane: 실패\n' }, undefined);
});
