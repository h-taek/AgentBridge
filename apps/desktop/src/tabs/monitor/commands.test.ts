// '모니터 열기' 명령: 초점 워크스페이스가 없으면 실행하지 않고, 있으면 그 워크스페이스의 탭을 연다(store는 가짜).
import { beforeEach, describe, expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({
  openTab: vi.fn(),
  state: { focusPath: null as string | null, focusWindow: null, windows: [], workspaces: [{ path: '/ws' }] },
}));
vi.mock('../../state/store', () => ({ openTab: m.openTab, state: m.state }));

const { runCommand } = await import('../../commands/registry');
await import('./commands');

beforeEach(() => {
  m.openTab.mockClear();
  m.state.focusPath = null;
});

describe('monitor.open command', () => {
  // 잡는 결함: 홈 화면에서 실행해 경로 없는 탭이 생긴다.
  it('does nothing when no workspace has focus', async () => {
    expect(await runCommand('monitor.open')).toBe(false);
    expect(m.openTab).not.toHaveBeenCalled();
  });

  // 잡는 결함: 다른 워크스페이스 경로로 열리거나 초점이 옮겨지지 않는다.
  it('opens the monitor tab of the focused workspace and moves focus to it', async () => {
    m.state.focusPath = '/ws';
    expect(await runCommand('monitor.open')).toBe(true);
    const [path, tab, opts] = m.openTab.mock.calls[0];
    expect(path).toBe('/ws');
    expect(tab).toMatchObject({ kind: 'monitor', data: { path: '/ws' } });
    expect(opts).toEqual({ focus: true });
  });
});
