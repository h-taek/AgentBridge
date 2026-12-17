import { describe, expect, it, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args), Channel: class {} }));

describe('fs calls wait for root registration', () => {
  // 잡는 결함: 창을 되살린 직후 편집기 탭의 첫 읽기가 그 워크스페이스의 뿌리 알리기(fs_watch_set)보다 먼저 백엔드에 닿아
  // outside-root로 거절된다. 알리기는 상태가 바뀐 직후의 효과에서 걸리므로 읽기보다 늦게 줄에 들어올 수 있다.
  it('sends a read only after a registration queued in the same tick has finished', async () => {
    const { fsRead, fsWatchSet, queueRegistration } = await import('./api');
    const order: string[] = [];
    let finish!: () => void;
    invoke.mockImplementation((cmd: string) => {
      if (cmd === 'fs_generation') return Promise.resolve(7);
      order.push(`start ${cmd}`);
      if (cmd === 'fs_watch_set') return new Promise<void>((r) => (finish = () => (order.push('done fs_watch_set'), r())));
      return Promise.resolve({ content: '', version: 'v', binary: false, tooLarge: false });
    });

    const read = fsRead('/ws/a.txt');
    void queueRegistration(() => fsWatchSet('/ws', ['/ws']));
    await new Promise((r) => setTimeout(r, 0));
    expect(order).toEqual(['start fs_watch_set']);
    finish();
    await read;
    expect(order).toEqual(['start fs_watch_set', 'done fs_watch_set', 'start fs_read']);
  });

  // 잡는 결함: 뿌리 알리기에 문서 세대를 싣지 않아 백엔드가 새 문서의 알리기까지 지난 세대로 보고 버린다.
  it('sends root registrations with the document generation', async () => {
    const { fsPreviewRoot, fsWatchSet } = await import('./api');
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === 'fs_generation' ? 7 : undefined));
    await fsWatchSet('/ws', ['/ws']);
    await fsPreviewRoot('/p');
    expect(invoke).toHaveBeenCalledWith('fs_watch_set', { generation: 7, workspacePath: '/ws', roots: ['/ws'] });
    expect(invoke).toHaveBeenCalledWith('fs_preview_root', { generation: 7, path: '/p' });
  });
});
