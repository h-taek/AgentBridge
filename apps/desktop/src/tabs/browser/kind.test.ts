import { beforeEach, describe, expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({
  openTab: vi.fn(),
  focusTab: vi.fn(),
  state: { workspaces: [] as unknown[], windows: [] as unknown[], focusPath: null as string | null },
}));
vi.mock('../../state/store', () => ({ openTab: m.openTab, focusTab: m.focusTab, state: m.state }));
vi.mock('../../core/client', () => ({ request: vi.fn(), on: () => () => undefined, onReady: () => () => undefined }));

const { default: kind } = await import('./index');
const { openFileInBrowser } = await import('./open');

const tab = (data: { address: string; title?: string }) => ({ id: 't', kind: 'browser', title: '', data });

describe('browser tab kind', () => {
  // 잡는 결함: 탭 제목이 워크스페이스 HTML의 파일 이름(spec/02 5.3절)이 아니거나, 웹 페이지 제목이 없을 때 빈 탭 제목이 된다.
  it('titles a workspace page by file name and a web page by title, then host', () => {
    expect(kind.title(tab({ address: '/repo/docs/a.html' }))).toBe('a.html');
    expect(kind.title(tab({ address: 'https://example.com/x', title: ' 예시 ' }))).toBe('예시');
    expect(kind.title(tab({ address: 'https://example.com/x' }))).toBe('example.com');
    expect(kind.title(tab({ address: '' }))).toBe('New browser tab');
  });

  // 잡는 결함: 앱을 다시 띄울 때 제목·이동 기록 같은 것까지 되살리거나, 주소가 없는 저장값을 탭으로 만든다(계획 4.2절 '주소만 되살린다').
  it('serializes and restores the address only', () => {
    expect(kind.serialize({ address: 'https://e.com', title: 'x' })).toEqual({ address: 'https://e.com' });
    expect(kind.restore({ address: 'https://e.com', title: 'x' })).toEqual({ address: 'https://e.com' });
    expect(kind.restore({ address: 3 })).toBeNull();
    expect(kind.restore(null)).toBeNull();
  });
});

describe('openFileInBrowser', () => {
  beforeEach(() => {
    m.openTab.mockReset();
    m.focusTab.mockReset();
    m.state.workspaces = [{ path: '/repo', groups: { g: { tabs: [{ id: 'b1', kind: 'browser', data: { address: '/repo/a.html' } }, { id: 'e1', kind: 'editor', data: { address: '/repo/b.html' } }] } } }];
  });

  // 잡는 결함: 같은 파일을 연 탭이 있는데 새 탭을 또 만든다(spec/02 5.2절). 편집기 탭의 같은 경로를 같은 파일 탭으로 착각한다.
  it('focuses an existing browser tab of the same file, otherwise opens a new one', () => {
    openFileInBrowser('/repo', '/repo/a.html');
    expect(m.focusTab).toHaveBeenCalledWith('b1');
    expect(m.openTab).not.toHaveBeenCalled();

    openFileInBrowser('/repo', '/repo/b.html');
    expect(m.openTab).toHaveBeenCalledWith('/repo', expect.objectContaining({ kind: 'browser', data: { address: '/repo/b.html' } }), { groupId: undefined });
  });
});
