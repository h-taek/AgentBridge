import { describe, expect, it, vi } from 'vitest';
import type { Tab } from '../../state/model';
import { createState, newPendingTab, watchCreate, watching } from './created';

vi.mock('../../core/client', () => ({
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: `id:${path}` })) }),
  request: vi.fn(async () => []),
  on: () => () => {},
  onReady: () => () => {},
  onWorkspaces: () => () => {},
}));
vi.mock('../../app_store/api', () => ({
  readAppSettings: async () => ({ confirmClose: false }),
  readWindowState: async () => null,
  writeWindowState: async () => {},
}));

const flush = () => new Promise((r) => setTimeout(r, 0));

const tab = (id: string, data: unknown): Tab => ({ id, kind: 'session', title: id, data });

describe('createState', () => {
  // 잡는 결함: 만들어지기 전(pending)을 성공으로 읽어 첫 지시를 비우면, 만들기가 실패했을 때 쓴 글이 사라진다.
  // 탭이 사라진 것(만들기 실패로 닫힘)을 성공으로 읽어도 같다.
  it('is created only once the tab data holds a sessionId', () => {
    expect(createState([tab('a', { pending: { harness: 'claude', prompt: 'x' } })], 'a')).toBe('pending');
    expect(createState([tab('a', { sessionId: 's1' })], 'a')).toBe('created');
    expect(createState([tab('b', { sessionId: 's1' })], 'a')).toBe('gone');
  });

  // 잡는 결함: 제출 전에 열려 있던 pending 탭(다른 세션)을 이번 제출의 탭으로 잡아 엉뚱한 탭의 성공으로 초안을 비운다.
  it('picks the new pending tab, not one that was open before', () => {
    const old = tab('old', { pending: { harness: 'claude', prompt: 'x' } });
    const fresh = tab('new', { pending: { harness: 'codex', prompt: 'y' } });
    expect(newPendingTab(new Set(['old']), [old, fresh])?.id).toBe('new');
    expect(newPendingTab(new Set(['old', 'new']), [old, fresh])).toBeNull();
    expect(newPendingTab(new Set(), [tab('t', { sessionId: 's' })])).toBeNull();
  });
});

describe('watchCreate', () => {
  // 잡는 결함: 세션 탭이 닫힌 것(만들기 실패)을 성공으로 읽어 첫 지시를 비우거나, 성공했는데 비우지 않아 같은 글이 남는다.
  // 지켜보는 동안에는 보내기를 막으므로(watching) 끝났을 때 풀리는지도 같이 본다.
  it('calls back only when the pending tab turns into a session, and stops watching either way', async () => {
    const store = await import('../../state/store');
    store.openWorkspace('/ws/a');
    const pending = (id: string) => ({ id, kind: 'session', title: id, data: { pending: { harness: 'claude', prompt: id } } });
    store.openTab('/ws/a', pending('t1'));
    store.openTab('/ws/a', pending('t2'));
    const created: string[] = [];
    watchCreate('t1', () => created.push('t1'));
    expect(watching()).toBe(true);
    store.setTabData('t1', { sessionId: 's1' });
    await flush();
    expect(created).toEqual(['t1']);
    expect(watching()).toBe(false);

    watchCreate('t2', () => created.push('t2'));
    store.closeTab('t2');
    await flush();
    expect(created).toEqual(['t1']);
    expect(watching()).toBe(false);
  });
});
