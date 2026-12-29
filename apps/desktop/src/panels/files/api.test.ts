import { describe, expect, it, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args), Channel: class {} }));

describe('fs calls wait for root registration', () => {
  // 잡는 결함: 창을 되살린 직후 검색 창의 첫 찾기가 그 워크스페이스의 뿌리 알리기(fs_watch_set)보다 먼저 백엔드에 닿아
  // 모르는 워크스페이스로 거절된다. 알리기는 상태가 바뀐 직후의 효과에서 걸리므로 찾기보다 늦게 줄에 들어올 수 있다.
  it('sends a find only after a registration queued in the same tick has finished', async () => {
    const { fsFind, fsWatchSet, queueRegistration } = await import('./api');
    const order: string[] = [];
    let finish!: () => void;
    invoke.mockImplementation((cmd: string) => {
      if (cmd === 'fs_generation') return Promise.resolve(7);
      order.push(`start ${cmd}`);
      if (cmd === 'fs_watch_set') return new Promise<void>((r) => (finish = () => (order.push('done fs_watch_set'), r())));
      return Promise.resolve([]);
    });

    const read = fsFind('/ws', 'a', 10);
    void queueRegistration(() => fsWatchSet('/ws', ['/ws'], [], null));
    await new Promise((r) => setTimeout(r, 0));
    expect(order).toEqual(['start fs_watch_set']);
    finish();
    await read;
    expect(order).toEqual(['start fs_watch_set', 'done fs_watch_set', 'start fs_find']);
  });

  // 잡는 결함: 뿌리 알리기에 문서 세대를 싣지 않아 백엔드가 새 문서의 알리기까지 지난 세대로 보고 버린다.
  it('sends root registrations with the document generation', async () => {
    const { fsWatchSet } = await import('./api');
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === 'fs_generation' ? 7 : undefined));
    await fsWatchSet('/ws', ['/ws'], [], null);
    expect(invoke).toHaveBeenCalledWith('fs_watch_set', { generation: 7, workspacePath: '/ws', roots: ['/ws'], itemPaths: [], layoutPath: null });
  });
});
