// 패널 폭: 사용자가 정한 폭은 창이 좁아져 줄어도 기억해 창이 넓어지면 돌아오고, 저장하는 것도 정한 폭이다(VS Code처럼).
// 창을 다시 불러왔을 때의 복원도 본다. core 연결·앱 저장소·오버레이는 가짜다.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const saved = vi.hoisted(() => ({ states: [] as Record<string, any>[], restore: null as Record<string, unknown> | null, setting: true, generation: 1 }));
vi.mock('../core/client', () => ({
  on: () => () => {},
  onReady: () => () => {},
  onWorkspaces: () => () => {},
  request: async () => [],
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: `id:${path}` })) }),
}));
vi.mock('../app_store/api', () => ({
  readAppSettings: async () => ({ restoreWindow: saved.restore !== null && saved.setting }),
  readWindowState: async () => saved.restore,
  writeWindowState: async (s: Record<string, any>) => void saved.states.push(s),
}));
vi.mock('../documentGeneration', () => ({ documentGeneration: async () => saved.generation }));
vi.mock('../overlays', () => ({ toast: async () => null }));

const setWidth = (w: number) => {
  Object.defineProperty(window, 'innerWidth', { configurable: true, value: w });
  window.dispatchEvent(new Event('resize'));
};

let store: typeof import('./store');
let stop: () => void;
beforeEach(async () => {
  vi.resetModules();
  saved.states = [];
  saved.restore = null;
  store = await import('./store');
  stop = store.connectStore();
  setWidth(1400);
});
afterEach(() => stop());

describe('panel widths follow the window and remember what the user set', () => {
  // 잡는 결함: 창을 줄이면 패널 폭이 줄어든 채 굳어, 창을 다시 넓혀도 사용자가 정한 폭으로 돌아오지 않는다.
  it('gives the panels their chosen width back when the window widens again', () => {
    store.resizeRight(500);
    expect(store.state.rightPanel.width).toBe(500);
    setWidth(900); // 900 - 400(가운데 최소) - 264(왼쪽) = 236
    expect(store.state.rightPanel.width).toBe(236);
    setWidth(1400);
    expect(store.state.rightPanel.width).toBe(500);
    // 왼쪽도 같다.
    store.resizeLeft(400);
    setWidth(1000); // 넘친 300을 오른쪽부터 줄인다
    expect([store.state.left.width, store.state.rightPanel.width]).toEqual([400, 200]);
    setWidth(1600);
    expect([store.state.left.width, store.state.rightPanel.width]).toEqual([400, 500]);
  });

  // 잡는 결함: 좁은 창에서 끝내면 줄어든 폭이 저장돼 다음 실행의 넓은 창에서도 좁게 시작한다.
  it('saves the chosen widths, not the shrunken ones', async () => {
    await store.restoreWindow();
    store.resizeRight(500);
    setWidth(900);
    expect(store.state.rightPanel.width).toBe(236);
    store.setRightPanel({ side: 'git' }); // 저장을 건다
    await store.flushSave();
    const last = saved.states.at(-1)!;
    expect(last.rightPanel.width).toBe(500);
  });

  // 잡는 결함: 저장된 정한 폭이 좁은 창에서 복원될 때 줄어든 값으로 기억돼 창을 넓혀도 안 돌아온다.
  it('restores the chosen width in a narrow window and gives it back when the window widens', async () => {
    saved.restore = { format: 1, workspaces: [], rightPanel: { open: true, side: 'files', width: 500 }, left: { open: true, width: 264 } };
    setWidth(900);
    await store.restoreWindow();
    expect(store.state.rightPanel.width).toBe(236);
    setWidth(1400);
    expect(store.state.rightPanel.width).toBe(500);
  });
});

// 잡는 결함: '창 복원'을 꺼 둔 앱에서 창을 다시 불러오면(메인 화면이 죽은 뒤에도) 열린 탭이 사라지고, 그 탭의 도는 세션도 붙을 화면이 없어 끝난다.
it('brings the tabs back after a reload even when the app opens without restoring', async () => {
  saved.restore = { format: 1, workspaces: [], rightPanel: { open: true, side: 'files', width: 333 }, left: { open: true, width: 264 } };
  saved.setting = false;
  await store.restoreWindow();
  expect(store.state.rightPanel.width).not.toBe(333);
  saved.generation = 2;
  await store.restoreWindow();
  expect(store.state.rightPanel.width).toBe(333);
});
