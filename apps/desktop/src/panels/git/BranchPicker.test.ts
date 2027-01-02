// 브랜치 목록 줄: 다른 작업 트리에 걸린 브랜치의 안내와 여는 곳.
import { describe, expect, it, vi } from 'vitest';
import type { Branches } from './api';

vi.mock('./api', () => ({ gitBranches: async () => ({ current: null, local: [], remote: [] }) }));
vi.mock('./actions', () => ({ switchTo: async () => true }));

const { buildItems } = await import('./BranchPicker');

const branches: Branches = {
  current: 'main',
  local: [
    { name: 'main', sha: 'a', upstream: null, worktree: null },
    { name: 'feature/x', sha: 'b', upstream: null, worktree: null },
    { name: 'other', sha: 'c', upstream: 'origin/other', worktree: '/trees/other' },
    { name: 'new', sha: 'e', upstream: null, worktree: '/trees/new' },
    { name: 'ergane/t1', sha: 'f', upstream: null, worktree: '/trees/t1' },
  ],
  remote: [
    { name: 'origin/main', sha: 'a' },
    { name: 'origin/other', sha: 'c' },
    { name: 'origin/new', sha: 'd' },
  ],
};

describe('buildItems', () => {
  // 잡는 결함: 다른 작업 트리에 걸린 브랜치를 옮기려다 git이 거절한다. 이 프로젝트의 서브가 쓰는 브랜치를 다른 프로젝트 것이라고 알린다.
  it('opens the folder that holds a branch and says who uses it', () => {
    const { local, remote } = buildItems(branches, '');
    expect(local.map((i) => [i.label, i.target.worktree, i.hint])).toEqual([
      ['main', null, undefined],
      ['feature/x', null, undefined],
      ['other', '/trees/other', 'In use in another project'],
      ['new', '/trees/new', 'In use in another project'],
      ['ergane/t1', '/trees/t1', 'In use by a subagent'],
    ]);
    // origin/new는 같은 이름의 지역 브랜치 'new'가 다른 워크스페이스에 있어도 그것이 이 원격을 따르지 않으므로 열지 않는다.
    expect(remote.map((i) => [i.label, i.target.worktree])).toEqual([['origin/main', null], ['origin/other', '/trees/other'], ['origin/new', null]]);
    expect(local.filter((i) => i.current).map((i) => i.label)).toEqual(['main']);
  });

  it('filters both lists by the typed text, ignoring case', () => {
    const { local, remote } = buildItems(branches, 'OTH');
    expect(local.map((i) => i.label)).toEqual(['other']);
    expect(remote.map((i) => i.label)).toEqual(['origin/other']);
  });
});
