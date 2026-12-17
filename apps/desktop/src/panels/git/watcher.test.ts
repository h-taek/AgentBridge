// 저장소 감시 구독 수 세기: 여러 구독자가 한 저장소를 잡고 놓는 규칙.
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { WatchItem } from './api';

const gitWatchSet = vi.hoisted(() => vi.fn(async (_items: WatchItem[]) => undefined));
vi.mock('./api', () => ({ gitWatchSet }));
vi.mock('../../state/store', () => ({ state: { workspaces: [{ path: '/ws' }] } }));
vi.mock('../files/roots', () => ({ rootsOf: (p: string) => [p, '/extra'] }));

const { acquireWatch, needsWorkTree, resetWatchForTest } = await import('./watcher');
const tick = () => new Promise((r) => setTimeout(r, 0));
const sent = () => gitWatchSet.mock.calls.map((c) => c[0]);

beforeEach(() => {
  resetWatchForTest();
  gitWatchSet.mockReset();
  gitWatchSet.mockResolvedValue(undefined);
});

describe('acquireWatch', () => {
  // 잡는 결함: Git 패널을 닫으면 파일 패널 표시·열린 diff 탭의 감시까지 풀려 외부 커밋이 반영되지 않는다. 마지막 구독자가
  // 놓을 때만 풀려야 한다.
  it('keeps watching until the last holder lets go', async () => {
    const panel = acquireWatch('/r', false);
    const diff = acquireWatch('/r', false);
    await tick();
    expect(sent()).toEqual([[{ cwd: '/r', workTree: false }]]);
    panel();
    await tick();
    expect(sent()).toHaveLength(1);
    diff();
    await tick();
    expect(sent().at(-1)).toEqual([]);
  });

  it('releases only once per holder, however often the release is called', async () => {
    const a = acquireWatch('/r', false);
    const b = acquireWatch('/r', false);
    await tick();
    a();
    a();
    a();
    await tick();
    expect(sent()).toHaveLength(1); // b가 아직 잡고 있다
    b();
    await tick();
    expect(sent().at(-1)).toEqual([]);
  });

  it('watches the work tree as long as any holder asks for it', async () => {
    const plain = acquireWatch('/sub', false);
    const tree = acquireWatch('/sub', true);
    await tick();
    expect(sent().at(-1)).toEqual([{ cwd: '/sub', workTree: true }]);
    tree();
    await tick();
    expect(sent().at(-1)).toEqual([{ cwd: '/sub', workTree: false }]);
    plain();
  });

  // 잡는 결함: 트리가 다시 그려질 때 놓았다 바로 잡는 것까지 백엔드에 보내면 감시가 껐다 켜지며 그 사이 변경을 놓친다.
  it('sends nothing when holders change within one tick and end where they started', async () => {
    const first = acquireWatch('/r', false);
    await tick();
    gitWatchSet.mockClear();
    first();
    const again = acquireWatch('/r', false);
    await tick();
    expect(gitWatchSet).not.toHaveBeenCalled();
    again();
  });

  it('sends every watched folder together, sorted', async () => {
    acquireWatch('/b', false);
    acquireWatch('/a', true);
    await tick();
    expect(sent()).toEqual([
      [
        { cwd: '/a', workTree: true },
        { cwd: '/b', workTree: false },
      ],
    ]);
  });

  it('sends the full list again after a failed update', async () => {
    gitWatchSet.mockRejectedValueOnce(new Error('down'));
    acquireWatch('/a', false);
    await tick();
    await tick();
    acquireWatch('/b', false);
    await tick();
    expect(sent().at(-1)).toEqual([
      { cwd: '/a', workTree: false },
      { cwd: '/b', workTree: false },
    ]);
  });
});

describe('needsWorkTree', () => {
  // 잡는 결함: 뿌리 안 폴더까지 작업 트리를 따로 감시하면 D4 감시와 겹치고, 뿌리 밖(격리 서브의 worktree)을 안 보면
  // 에이전트가 고친 파일이 안 뜬다.
  it('is true only for folders outside every open workspace root', () => {
    expect(needsWorkTree('/ws')).toBe(false);
    expect(needsWorkTree('/ws/sub')).toBe(false);
    expect(needsWorkTree('/extra')).toBe(false);
    expect(needsWorkTree('/ws-trees/sub')).toBe(true);
    expect(needsWorkTree('/Users/me/agentbridge/trees/x')).toBe(true);
  });
});
