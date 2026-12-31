// 작업 공간 구성 파일(layout.json)의 읽기 · 고쳐 쓰기(spec/02 6.1절, spec/03 6.3 · 6.4절). 디스크 · 알림 · 앱 상태는 가짜다.
import { beforeEach, describe, expect, it, vi } from 'vitest';

const FILE = '/erg/workspaces/w1/layout.json';
const disk = vi.hoisted(() => ({ text: null as string | null, before: null as null | (() => void), fail: null as Error | null }));
const toast = vi.hoisted(() => vi.fn(async (_t: unknown) => null));

vi.mock('../../overlays', () => ({ toast }));
vi.mock('../../state/store', () => ({ state: { workspaces: [{ path: '/p', workspaceId: 'w1' }] } }));
vi.mock('../../shell/scratchpad', () => ({ scratchpadPath: () => '/erg/scratchpad' }));
vi.mock('./api', async () => {
  const { AppError } = await import('../../invoke');
  return {
    fsRead: async (path: string) => {
      if (path !== FILE || disk.text === null) throw new AppError('not-found', path);
      return { content: disk.text, version: disk.text };
    },
    fsCreate: async () => undefined,
    fsWrite: async (_path: string, content: string, expected: string | null) => {
      disk.before?.();
      disk.before = null;
      if (disk.fail) throw disk.fail;
      if (disk.text !== expected) throw new AppError('conflict', 'changed');
      disk.text = content;
    },
  };
});

const { addRoots, followMoves, loadLayout, rootsOf, sectionsOf } = await import('./roots');
const saved = () => JSON.parse(disk.text!) as Record<string, unknown>;

beforeEach(async () => {
  Object.assign(disk, { text: '{}', before: null, fail: null });
  await loadLayout('/p');
  toast.mockClear();
});

describe('workspace layout file', () => {
  // 잡는 결함: 형식이 틀린 동안 더한 폴더와 섹션이 화면에서 사라지거나, 폴더 추가가 사용자가 고치던 파일을 덮는다.
  it('keeps the last good layout and leaves a broken file alone', async () => {
    disk.text = '{"folders":["/x"],"sections":[{"name":"문서","items":["docs"]}]}';
    await loadLayout('/p');
    disk.text = '{"folders":["/x"],"sections":[{"items":["docs"]}]}';
    const broken = disk.text;
    await loadLayout('/p');
    await addRoots('/p', ['/y']);
    expect(disk.text).toBe(broken);
    expect(rootsOf('/p')).toEqual(['/p', '/x']);
    expect(sectionsOf('/p')).toEqual([{ name: '문서', items: ['/p/docs'] }]);
    expect(toast).toHaveBeenCalledTimes(2);

    disk.text = '{"folders":["/z"]}';
    await loadLayout('/p');
    expect(rootsOf('/p')).toEqual(['/p', '/z']);
  });

  // 잡는 결함: 폴더를 더할 때 섹션이나 앱이 모르는 칸이 지워지거나, 읽은 뒤 사용자가 고친 것이 사라진다.
  it('adds a folder on top of what is on disk now, keeping sections and unknown fields', async () => {
    disk.before = () => (disk.text = '{"note":1,"sections":[{"name":"A","items":["a"],"color":"red"}]}');
    await addRoots('/p', ['/x']);
    expect(saved()).toEqual({ note: 1, sections: [{ name: 'A', items: ['a'], color: 'red' }], folders: ['/x'] });
    expect(rootsOf('/p')).toEqual(['/p', '/x']);
  });

  // 잡는 결함: 쓰지 못했는데 더한 폴더가 화면에 보이다가 다시 켜면 사라진다.
  it('does not show a folder it could not save', async () => {
    disk.fail = new Error('disk full');
    await addRoots('/p', ['/x']);
    expect(rootsOf('/p')).toEqual(['/p']);
    expect(toast).toHaveBeenCalledTimes(1);
  });

  // 잡는 결함: 섹션에 넣은 항목이나 그것을 품은 폴더의 이름을 바꾸거나 밖으로 옮기면 섹션에서 사라진다.
  it('follows renamed and moved items, relative inside the project and absolute outside', async () => {
    disk.text = '{"sections":[{"name":"A","items":["docs/a.md","docs2/b.md","/p/docs/c.md"]}]}';
    await loadLayout('/p');
    await followMoves([{ from: '/p/docs', to: '/p/text' }]);
    expect(saved().sections).toEqual([{ name: 'A', items: ['text/a.md', 'docs2/b.md', '/p/text/c.md'] }]);
    await followMoves([{ from: '/p/text/a.md', to: '/x/a.md' }]);
    expect(sectionsOf('/p')[0].items).toEqual(['/x/a.md', '/p/docs2/b.md', '/p/text/c.md']);
  });
});
