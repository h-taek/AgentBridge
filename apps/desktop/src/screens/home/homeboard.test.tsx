// 홈 몸체를 실제 mountBoard로 마운트한다. core 연결·알림·앱 저장소만 가짜다.
// mountBoard는 마운트 중에 동기로 post({ type: 'ready' })를 부른다 — 그 길이 아직 만들어지지 않은 것을 읽으면 onMount가 멈춘다.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';
import type { Board } from '@agentbridge/ui/protocol';

const board: Board = {
  groups: [
    {
      workspaceId: 'w1',
      title: 'repo',
      workspacePath: '/repo',
      open: true,
      cards: [
        { sessionId: 's1', harness: 'claude', title: 'one', running: true, activity: 'idle', lastActivityAt: new Date().toISOString(), hidden: false },
        { sessionId: 's2', harness: 'codex', title: 'two', running: false, activity: 'idle', lastActivityAt: new Date().toISOString(), hidden: false },
      ],
    },
  ],
};
const request = vi.fn(async (method: string, _params?: unknown): Promise<unknown> => (method === 'board.get' ? board : null));
vi.mock('../../core/client', () => ({
  conn: () => ({ epoch: 1, state: 'ready' }),
  connOf: () => ({ epoch: 1, state: 'ready' }),
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: path === '/link/repo' ? 'w1' : `id:${path}` })) }),
  request: (method: string, params?: unknown, device?: string) => (device ? request(`${device}:${method}`, params) : request(method, params)),
  on: () => () => {},
  onReady: () => () => {},
  onWorkspaces: () => () => {},
}));
vi.mock('../../app_store/api', () => ({
  readAppSettings: async () => ({ confirmClose: false }),
  readWindowState: async () => null,
  writeWindowState: async () => {},
}));
vi.mock('../../overlays', () => ({
  openMenu: vi.fn(async () => null),
  openPopover: () => () => {},
  confirm: vi.fn(async () => null),
  toast: vi.fn(async () => null),
}));

import { handleBoardPost, type HomeDeps } from './actions';
import { boardRequests, HomeBoard } from './HomeBoard';
import { noteSession } from '../../core/sessionDevice';
import { closeWorkspace, setCenter, openWorkspace, state } from '../../state/store';

const flush = () => new Promise((r) => setTimeout(r, 0));
let dispose: () => void;
let host: HTMLDivElement;

beforeEach(() => {
  request.mockReset();
  request.mockImplementation(async (method: string) => (method === 'board.get' ? board : method === 'session.list' ? [] : null));
  class RO {
    observe() {}
    disconnect() {}
  }
  vi.stubGlobal('ResizeObserver', RO);
  vi.stubGlobal('CSS', { escape: (s: string) => s });
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener() {}, removeEventListener() {} }));
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  host = document.createElement('div');
  document.body.append(host);
});
afterEach(() => {
  dispose?.();
  for (const w of [...state.workspaces]) closeWorkspace(w.path); // store는 모듈 하나라 시험 사이에 남는다
  host.remove();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const cardsIn = (): HTMLElement[] => [...host.querySelectorAll<HTMLElement>('[data-probe="home.card"]')];

describe('홈 몸체 마운트', () => {
  // jsdom은 칸 크기를 못 재 격자 그리기를 건너뛴다 — 크기를 준다.
  beforeEach(() => {
    Object.defineProperty(HTMLElement.prototype, 'clientWidth', { configurable: true, get: () => 1440 });
    Object.defineProperty(HTMLElement.prototype, 'clientHeight', { configurable: true, get: () => 900 });
  });
  afterEach(() => {
    delete (HTMLElement.prototype as { clientWidth?: number }).clientWidth;
    delete (HTMLElement.prototype as { clientHeight?: number }).clientHeight;
  });

  it('마운트가 끝까지 가서 board.get을 보내고 받은 판의 카드를 그린다', async () => {
    dispose = render(() => <HomeBoard />, host);
    await flush();
    expect(request).toHaveBeenCalledWith('board.get', {});
    expect(cardsIn().map((c) => c.querySelector('.name')!.textContent)).toEqual(['one', 'two']);
  });

  it('위쪽 여백은 부르는 쪽이 props로 정한다', () => {
    dispose = render(() => <HomeBoard topInset={62} />, host);
    expect(host.querySelector<HTMLElement>('.home-board-frame')!.style.paddingTop).toBe('62px');
  });

  it('이름 쓰기가 실패하면 마지막으로 받은 판으로 바로 되돌린다(판을 다시 받지 못해도)', async () => {
    dispose = render(() => <HomeBoard />, host);
    await flush();
    // 이제부터 core가 판도 이름 고치기도 거절한다
    request.mockImplementation(async (method: string) => {
      throw new Error(`down ${method}`);
    });
    const name = cardsIn()[0].querySelector<HTMLElement>('.name')!;
    name.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    const input = name.querySelector('input')!;
    input.value = '새 이름';
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await flush();
    expect(request).toHaveBeenCalledWith('session.rename', { sessionId: 's1', title: '새 이름' });
    expect(cardsIn()[0].querySelector('.name')!.textContent).toBe('one');
  });

  it('심볼릭 링크 경로로 연 워크스페이스의 카드는 같은 workspaceId로 열린 것으로 보고 다시 등록하지 않는다', async () => {
    openWorkspace('/link/repo'); // core가 보드의 '/repo'와 같은 workspaceId 'w1'로 푼다
    setCenter('home');
    dispose = render(() => <HomeBoard />, host);
    await flush();
    const before = state.workspaces.map((w) => w.path);
    cardsIn()[0].dispatchEvent(new MouseEvent('click', { bubbles: true }));
    await flush();
    expect(state.workspaces.map((w) => w.path)).toEqual(before);
    expect(request).toHaveBeenCalledWith('board.open', { sessionId: 's1' });
  });

  it('이 앱이 열지 않은 워크스페이스의 카드를 눌러도 카드가 열릴 때까지 홈에 머문다', async () => {
    openWorkspace('/other');
    setCenter('home');
    dispose = render(() => <HomeBoard />, host);
    await flush();
    expect(state.center).toBe('home');
    cardsIn()[0].dispatchEvent(new MouseEvent('click', { bubbles: true }));
    await flush();
    expect(state.workspaces.map((w) => w.path)).toContain('/repo');
    expect(request).toHaveBeenCalledWith('board.open', { sessionId: 's1' });
    expect(state.center).toBe('home');
  });

  // 잡는 결함: 원격 카드를 숨기면 숨김이 이 기기에 저장돼 다시 받은 판에 그대로 나온다. 원격 카드를 누르면 그 기기의 앱에 탭이 열린다.
  it('원격 카드의 숨김은 그 기기에 저장하고, 누르면 이 앱에 연다', async () => {
    const path = 'ssh://mini/repo';
    noteSession('r1', 'mini');
    const remote = { ...board.groups[0], workspaceId: 'ssh://mini:w1', workspacePath: path, cards: [{ ...board.groups[0].cards[0], sessionId: 'r1' }] };
    const deps = { board: () => ({ groups: [...board.groups, remote] }), request: boardRequests } as unknown as HomeDeps;
    handleBoardPost(deps, { type: 'hide', hidden: true, cards: [{ workspaceId: 'w1', sessionId: 's1' }, { workspaceId: remote.workspaceId, sessionId: 'r1' }] });
    expect(request).toHaveBeenCalledWith('board.setHidden', { sessionIds: ['s1'], hidden: true });
    expect(request).toHaveBeenCalledWith('mini:board.setHidden', { sessionIds: ['r1'], hidden: true });
    request.mockImplementation(async () => []);
    await deps.request.open('r1');
    expect(request.mock.calls.filter(([m]) => m.endsWith('board.open'))).toEqual([]);
  });
});
