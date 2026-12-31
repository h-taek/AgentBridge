// 브랜치 목록 줄: 막힘 상태에서 어느 줄이 꺼지는지.
import { describe, expect, it, vi } from 'vitest';
import type { Branches } from './api';

vi.mock('./api', () => ({ gitBranches: async () => ({ current: null, local: [], remote: [] }) }));
vi.mock('./actions', () => ({ switchTo: async () => true }));
vi.mock('./guard', () => ({ canSwitchBranch: async () => ({ ok: true }) }));

const { buildItems } = await import('./BranchPicker');

const branches: Branches = {
  current: 'main',
  local: [
    { name: 'main', sha: 'a', upstream: null, worktree: null },
    { name: 'feature/x', sha: 'b', upstream: null, worktree: null },
    { name: 'other', sha: 'c', upstream: 'origin/other', worktree: '/trees/other' },
    { name: 'new', sha: 'e', upstream: null, worktree: '/trees/new' },
  ],
  remote: [
    { name: 'origin/main', sha: 'a' },
    { name: 'origin/other', sha: 'c' },
    { name: 'origin/new', sha: 'd' },
  ],
};

describe('buildItems', () => {
  // 잡는 결함: 막힘인데 목록이 눌려 옮겨지거나, 반대로 다른 워크스페이스를 여는 줄까지 꺼져 갈 길이 없어진다.
  it('turns off plain switches when blocked, keeps the current branch and worktree-owned branches usable', () => {
    const { local, remote } = buildItems(branches, '', { ok: false, reason: 'x' });
    expect(local.map((i) => [i.label, i.off])).toEqual([['main', false], ['feature/x', true], ['other', false], ['new', false]]);
    // origin/new는 같은 이름의 지역 브랜치 'new'가 다른 워크스페이스에 있어도 그것이 이 원격을 따르지 않으므로 열지 않는다.
    expect(remote.map((i) => [i.label, i.off])).toEqual([['origin/main', true], ['origin/other', false], ['origin/new', true]]);
    expect(remote[1].target).toEqual({ kind: 'remote', name: 'origin/other', worktree: '/trees/other' });
  });

  it('turns nothing off while the check is pending or passes, and marks the current branch', () => {
    for (const g of [null, { ok: true as const }]) {
      const { local, remote } = buildItems(branches, '', g);
      expect([...local, ...remote].every((i) => !i.off)).toBe(true);
      expect(local[0].current).toBe(true);
    }
  });

  it('filters both lists by the typed text, ignoring case', () => {
    const { local, remote } = buildItems(branches, 'OTH', null);
    expect(local.map((i) => i.label)).toEqual(['other']);
    expect(remote.map((i) => i.label)).toEqual(['origin/other']);
  });
});
