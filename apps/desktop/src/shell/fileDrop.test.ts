// 파일 끌어 놓기 판정(spec/02 6.3절 '파일 끌어 놓기'). 칸 판정(Stage)과 상태 · 세션 탭은 가짜다.
import { beforeEach, describe, expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({
  target: null as null | { gid: string; zone: 'center' | 'right' | 'down' },
  hints: [] as unknown[],
  opened: [] as string[],
  workspaces: [] as string[],
  inserted: [] as string[][],
  dropped: [] as string[][],
  groups: {} as Record<string, string | null>,
  at: null as null | [number, number],
  handler: null as null | ((e: { payload: unknown }) => void),
}));

vi.mock('./Stage', () => ({
  fileDropTarget: (x: number, y: number) => ((m.at = [x, y]), m.target),
  showFileDrop: (h: unknown) => m.hints.push(h),
}));
vi.mock('../state/store', () => ({
  state: {
    get workspaces() {
      return [{ path: '/w', groups: Object.fromEntries(Object.entries(m.groups).map(([gid, active]) => [gid, { activeTabId: active }])) }];
    },
  },
  openFileTabIn: (p: string, gid: string, zone: string) => m.opened.push(`${p}@${gid}:${zone}`),
  openFileTab: (p: string) => m.opened.push(`${p}@focus`),
  openWorkspace: (p: string) => m.workspaces.push(p),
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (_name: string, handler: (e: { payload: unknown }) => void) => ((m.handler = handler), () => undefined),
}));

const { live } = await import('../tabs/session/live');
const { beginFileDrag, moveFileDrag, endFileDrag, listenFileDrops } = await import('./fileDrop');
const { setZoomLevel } = await import('../ui/zoomLevel');

beforeEach(() => {
  Object.assign(m, { target: null, hints: [], opened: [], workspaces: [], inserted: [], dropped: [] });
  m.groups = { gs: 'tab-s', ge: 'tab-e' };
  live.clear();
  live.set('tab-s', {
    tabId: 'tab-s',
    kind: 'session',
    ctl: {} as never,
    insertPaths: (p) => m.inserted.push(p),
    dropFiles: async (p) => (m.dropped.push(p), null),
  });
});

describe('file drag and drop', () => {
  // 잡는 결함: Shift 없이 세션 탭 위에 놓았는데 탭으로 열지 않고 경로를 넣거나, 놓기 전에 Shift 안내를 안 띄운다(VS Code 'Hold
  // Shift to drop into editor'). 가장자리에 놓아도 칸을 나누지 않는다.
  it('opens a plain drop as a tab even over a session, splitting at the edges, with the Shift prompt in the center', async () => {
    m.target = { gid: 'gs', zone: 'center' };
    beginFileDrag('finder', ['/x/a.png'], [false], false);
    moveFileDrag(10, 10, false);
    expect(m.hints.at(-1)).toEqual({ gid: 'gs', zone: 'center', prompt: true });
    m.target = { gid: 'gs', zone: 'right' };
    moveFileDrag(90, 10, false);
    expect(m.hints.at(-1)).toEqual({ gid: 'gs', zone: 'right', prompt: false });
    await endFileDrag(90, 10, false);
    expect(m.opened).toEqual(['/x/a.png@gs:right']);
    expect(m.dropped).toEqual([]);
  });

  // 잡는 결함: 끄는 도중 본 Shift를 놓기 직전에 손을 떼면 잊어 탭으로 열린다(익스텐션의 래치와 다르다). Finder 파일은 core 복사
  // 길(dropFiles)로, 트리 줄은 원래 경로(insertPaths)로 넣어야 한다.
  it('keeps Shift once seen and inserts Finder files through the copy and tree rows as they are', async () => {
    m.target = { gid: 'gs', zone: 'right' };
    beginFileDrag('finder', ['/x/a.png'], [false], false);
    moveFileDrag(10, 10, true);
    await endFileDrag(10, 10, false);
    expect(m.dropped).toEqual([['/x/a.png']]);
    expect(m.opened).toEqual([]);
    beginFileDrag('tree', ['/w/b.ts'], [false], true);
    await endFileDrag(10, 10, false);
    expect(m.inserted).toEqual([['/w/b.ts']]);
  });

  // 잡는 결함: Shift로 놓아도 세션 · 터미널이 아닌 칸(편집기)이면 넣을 곳이 없는데 아무 일도 안 하거나, 폴더를 탭으로 열려 한다.
  // Finder 폴더는 프로젝트로 열고 트리 폴더는 열 것이 없다(VS Code). 트리 줄을 칸 밖(트리)에 도로 놓았는데 초점 칸에 연다.
  it('opens files in a non-terminal pane even with Shift, Finder folders as projects and ignores tree folders', async () => {
    m.target = { gid: 'ge', zone: 'center' };
    beginFileDrag('finder', ['/x/dir', '/x/c.md'], [true, false], true);
    await endFileDrag(10, 10, true);
    expect(m.workspaces).toEqual(['/x/dir']);
    expect(m.opened).toEqual(['/x/c.md@ge:center']);
    beginFileDrag('tree', ['/w/sub'], [true], false);
    await endFileDrag(10, 10, false);
    expect(m.workspaces).toEqual(['/x/dir']);
    m.target = null;
    beginFileDrag('tree', ['/w/d.ts'], [false], false);
    await endFileDrag(10, 10, false);
    expect(m.opened).toEqual(['/x/c.md@ge:center']);
  });

  // 잡는 결함: Finder 끌기 위치(창 안 포인트)를 devicePixelRatio로 나눠 판정 지점이 실제의 절반 거리로 가고, 커서 아래가 아닌
  // 칸에 놓을 자리가 뜬다. devicePixelRatio에는 레티나 배율까지 들어 있어(1.8 = 2 × 0.9) 앱 배율로만 나눠야 한다.
  it('turns a Finder drag position from window points into page pixels by the app zoom', () => {
    Object.defineProperty(window, 'devicePixelRatio', { value: 1.8, configurable: true });
    setZoomLevel(0.9);
    listenFileDrops();
    m.handler!({ payload: { phase: 'enter', paths: ['/x/a.png'], dirs: [false], position: { x: 900, y: 450 }, shift: false } });
    expect(m.at).toEqual([1000, 500]);
    m.handler!({ payload: { phase: 'leave', shift: false } });
    setZoomLevel(1);
  });
});
