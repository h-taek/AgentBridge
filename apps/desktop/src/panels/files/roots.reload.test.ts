// 페이지 로드 뒤 뿌리 알리기의 세대 확인. Tauri invoke와 앱 상태·저장소는 가짜다(api.ts·roots.ts는 진짜).
import { describe, expect, it, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args), Channel: class {} }));
vi.mock('../../state/store', async () => {
  const { createStore } = await import('solid-js/store');
  const [state, setState] = createStore({
    center: 'tabs',
    newSessionFolder: null as string | null,
    workspaces: [{ path: '/a' }, { path: '/b' }],
  });
  return { state, setState };
});
vi.mock('../../app_store/api', () => ({
  readWorkspaces: async () => ({ workspaces: {} }),
  writeWorkspaces: async () => undefined,
}));
vi.mock('../../overlays', () => ({ toast: async () => null }));

const settle = async () => {
  for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
};

describe('root registration after the page loads', () => {
  // 잡는 결함: 문서가 세대를 받은 뒤 페이지 로드 훅이 세대를 올리고 앞서 알린 뿌리를 지웠는데, 그 뒤 알릴 일이 없으면 거절도
  // 오지 않아 뿌리가 끝내 등록되지 않는다 — 페이지 로드 뒤 세대를 확인해 바뀌었으면 다시 알려야 한다.
  it('registers every root again when the generation changed by the time the page loaded', async () => {
    let backend = 1;
    const accepted: { generation: number; workspacePath?: string }[] = [];
    invoke.mockImplementation(async (cmd: string, args: { generation: number; workspacePath?: string }) => {
      if (cmd === 'fs_generation') return backend;
      if (args.generation !== backend) throw { kind: 'unavailable', message: 'old', data: { reason: 'generation' } };
      if (cmd === 'fs_watch_set') accepted.push(args);
      return null;
    });
    const { startFileRoots } = await import('./roots');
    startFileRoots();
    await settle();
    expect(accepted.map((a) => a.workspacePath).sort()).toEqual(['/a', '/b']);

    backend = 2;
    window.dispatchEvent(new Event('load'));
    await settle();
    const again = accepted.filter((a) => a.generation === 2).map((a) => a.workspacePath);
    expect(again.sort()).toEqual(['/a', '/b']);
  });
});
