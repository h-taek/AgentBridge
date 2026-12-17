// 작업 공간 구성(extraRoots) 읽기·쓰기. 앱 저장소·fs·알림은 가짜다.
import { describe, expect, it, vi } from 'vitest';

const stored: { file: unknown } = { file: null };
const writeWorkspaces = vi.fn(async (_f: unknown) => undefined);
const toast = vi.fn(async (_t: unknown) => null);

vi.mock('../../app_store/api', () => ({
  readWorkspaces: async () => stored.file,
  writeWorkspaces: (f: unknown) => writeWorkspaces(f),
}));
vi.mock('../../overlays', () => ({ toast: (t: unknown) => toast(t) }));
vi.mock('../../state/store', () => ({ state: { center: 'tabs', newSessionFolder: null, workspaces: [] } }));
vi.mock('./api', () => ({
  fsPreviewRoot: async () => undefined,
  fsWatchSet: async () => undefined,
  queueRegistration: async (job: () => Promise<void>) => job(),
}));

describe('workspace roots file', () => {
  // 잡는 결함: 한 워크스페이스 항목에 extraRoots가 빠져 있으면 파일 전체를 못 읽은 것으로 보아 다른 워크스페이스에 더한 뿌리까지
  // 사라지고, 다음 쓰기가 그것을 지운다. 쓰기가 실패해도 화면은 더한 뿌리를 보이다 재시작하면 사라진다.
  it('reads entries without extraRoots as empty and undoes a change it could not save', async () => {
    stored.file = { workspaces: { '/a': {}, '/b': { extraRoots: ['/x'] } } };
    const { addRoots, rootsOf } = await import('./roots');
    await addRoots('/a', []);
    expect(rootsOf('/b')).toEqual(['/b', '/x']);
    expect(rootsOf('/a')).toEqual(['/a']);

    writeWorkspaces.mockRejectedValueOnce(new Error('disk full'));
    await addRoots('/a', ['/y']);
    expect(rootsOf('/a')).toEqual(['/a']);
    expect(toast).toHaveBeenCalledTimes(1);
  });

  // 잡는 결함: 앞 변경을 쓰는 동안 더한 뿌리가, 앞 쓰기가 실패해 되돌릴 때 함께 사라진다(화면에서도, 다음 쓰기에서도).
  it('keeps a later change when an earlier save fails', async () => {
    const { addRoots, rootsOf } = await import('./roots');
    let fail!: (e: Error) => void;
    writeWorkspaces.mockImplementationOnce(() => new Promise((_, reject) => (fail = reject)));
    const first = addRoots('/c', ['/p']);
    await new Promise((r) => setTimeout(r, 0));
    const second = addRoots('/c', ['/q']);
    await new Promise((r) => setTimeout(r, 0));
    fail(new Error('disk full'));
    await first;
    await second;
    expect(rootsOf('/c')).toEqual(['/c', '/q']);
    const last = writeWorkspaces.mock.calls.at(-1)?.[0] as { workspaces: Record<string, { extraRoots: string[] }> };
    expect(last.workspaces['/c']).toEqual({ extraRoots: ['/q'] });
  });
});
