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

// 큰 글을 조각으로 읽고 쓰는 차례. 받는 쪽은 백엔드의 fs/pieces.rs다.
describe('a text too long for one message', () => {
  /** 부른 명령과 인자. 글은 바이트로 오므로 글자로 되돌린다. */
  const record = (answer: (command: string) => unknown) => {
    const calls: [string, Record<string, unknown>][] = [];
    invoke.mockImplementation(async (command: string, args: unknown, options?: { headers: Record<string, string> }) => {
      const sent = ArrayBuffer.isView(args) ? { ...JSON.parse(options!.headers['ergane-args']), content: new TextDecoder().decode(args) } : args;
      calls.push([command, sent as Record<string, unknown>]);
      return answer(command);
    });
    return calls;
  };

  // 잡는 결함: 첫 조각이나 마지막 조각이 빠진 채 열리거나, 버전이 비어 저장이 늘 충돌한다. 메모리가 모자란데 열어 화면이 죽는다.
  it('is read to its last piece, or not at all without the memory for it', async () => {
    const { fsReadText } = await import('./api');
    const rest = [{ content: 'b', version: null }, { content: 'c', version: 'v3' }];
    let fits = true;
    const calls = record((command) => {
      if (command === 'fs_read') return { content: 'a', version: 'L', binary: false, tooLarge: false, size: 3, more: 7 };
      if (command === 'fs_fits') return fits;
      return command === 'fs_read_more' ? rest.shift() : null;
    });
    expect(await fsReadText('/a')).toMatchObject({ content: ['a', 'b', 'c'], version: 'v3' });
    fits = false;
    expect(await fsReadText('/a')).toMatchObject({ content: null, noMemory: true });
    expect(calls.at(-1)).toEqual(['fs_pieces_drop', { id: 7 }]);
  });

  // 잡는 결함: 나눠 보낸 글이 빠지거나 뒤섞여 저장되고, 보내다 실패한 조각이 디스크에 남는다.
  it('is written whole and in order, and dropped when sending fails', async () => {
    const { fsWriteText } = await import('./api');
    const text = ['가'.repeat(3_000_000), 'b'.repeat(6_000_000), 'c'];
    let calls = record((command) => (command === 'fs_write_start' ? 9 : command === 'fs_write_end' ? { version: 'v2' } : null));
    expect(await fsWriteText('/a', text, 'v1')).toEqual({ version: 'v2' });
    const sent = calls.filter(([c]) => c === 'fs_write_more').map(([, a]) => a.content as string);
    expect(sent.length).toBeGreaterThan(1);
    expect(sent.join('') === text.join('')).toBe(true);
    expect(calls.at(-1)).toEqual(['fs_write_end', { id: 9, path: '/a', expectedVersion: 'v1' }]);

    calls = record((command) => {
      if (command === 'fs_write_more') throw new Error('disk full');
      return command === 'fs_write_start' ? 9 : null;
    });
    await expect(fsWriteText('/a', text, 'v1')).rejects.toThrow('disk full');
    expect(calls.at(-1)).toEqual(['fs_pieces_drop', { id: 9 }]);
  });
});
