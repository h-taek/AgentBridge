// 뿌리 알리기가 문서 세대 거절을 받았을 때. Tauri invoke와 앱 상태·저장소는 가짜다(api.ts·roots.ts는 진짜).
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

describe('root registration and the document generation', () => {
  // 잡는 결함: 문서가 세대를 받은 뒤에 페이지 로드 훅이 세대를 올리면(앞 세대를 쥔 채) 그 뒤 알리기가 계속 거절되고, 훅이 지운
  // 앞서 알린 뿌리도 되살아나지 않아 파일 패널·편집기가 outside-root로 막힌다.
  it('refetches the generation and registers every root again after a generation refusal', async () => {
    let backend = 1;
    const accepted: { generation: number; workspacePath?: string }[] = [];
    invoke.mockImplementation(async (cmd: string, args: { generation: number; workspacePath?: string }) => {
      if (cmd === 'fs_generation') return backend;
      if (args.generation !== backend) throw { kind: 'unavailable', message: 'old', data: { reason: 'generation' } };
      if (cmd === 'fs_watch_set') accepted.push(args);
      return null;
    });
    const store = (await import('../../state/store')) as unknown as {
      setState: (k: 'workspaces', v: { path: string }[]) => void;
    };
    const { startFileRoots } = await import('./roots');
    startFileRoots();
    await settle();
    expect(accepted.map((a) => a.workspacePath).sort()).toEqual(['/a', '/b']);

    backend = 2;
    store.setState('workspaces', [{ path: '/a' }, { path: '/b' }, { path: '/c' }]);
    await settle();
    const again = accepted.filter((a) => a.generation === 2).map((a) => a.workspacePath);
    expect(again.sort()).toEqual(['/a', '/b', '/c']);
  });
});
