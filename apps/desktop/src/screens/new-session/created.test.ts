import { describe, expect, it, vi } from 'vitest';
import type { Tab } from '../../state/model';
import { createSignal } from 'solid-js';
import { canRestoreInto, composerEmpty, createState, watchCreate, watching, whenFree } from './created';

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
});

describe('canRestoreInto', () => {
  const sent = { prompt: 'A 글', files: [1] };

  // 잡는 결함: 늦게 온 생성 실패의 되돌림이, 그 사이 새로 쓰던 다른 글(B)을 덮어 지운다. 비었거나 제출 그대로면 채워도 된다.
  it('fills an empty or unchanged composer but never one being written over', () => {
    expect(canRestoreInto({ prompt: '', files: [] }, sent)).toBe(true);
    expect(canRestoreInto({ prompt: ' \n', files: [] }, null)).toBe(true);
    expect(canRestoreInto({ prompt: 'A 글', files: [1] }, sent)).toBe(true);
    expect(canRestoreInto({ prompt: 'B 글', files: [1] }, sent)).toBe(false);
    expect(canRestoreInto({ prompt: 'A 글', files: [] }, sent)).toBe(false);
    expect(canRestoreInto({ prompt: 'B 글', files: [] }, null)).toBe(false);
  });
});

describe('watchCreate', () => {
  // 잡는 결함: 세션 탭이 닫힌 것(만들기 실패)을 성공으로 읽어 첫 지시를 비우거나, 성공했는데 비우지 않아 같은 글이 남는다.
  // 지켜보는 동안에는 보내기를 막으므로(watching) 끝났을 때 풀리는지도 같이 본다.
  it('calls back only when the pending tab turns into a session, and stops watching either way', async () => {
    const store = await import('../../state/store');
    store.openWorkspace('/ws/a');
    // 제출이 돌려받은 탭 id로 감시한다: 같은 때 열린 다른 pending 탭(터미널 등)의 성공으로 비우지 않는다.
    const t1 = store.startSession('/ws/a', { harness: 'claude', prompt: 't1' });
    const t2 = store.startSession('/ws/a', { harness: 'codex', prompt: 't2' });
    const created: string[] = [];
    watchCreate(t1, () => created.push('t1'));
    expect(watching()).toBe(true);
    store.setTabData(t2, { sessionId: 'other' });
    await flush();
    expect(created).toEqual([]);
    store.setTabData(t1, { sessionId: 's1' });
    await flush();
    expect(created).toEqual(['t1']);
    expect(watching()).toBe(false);

    const t3 = store.startSession('/ws/a', { harness: 'agy', prompt: 't3' });
    watchCreate(t3, () => created.push('t3'));
    store.closeTab(t3);
    await flush();
    expect(created).toEqual(['t1']);
    expect(watching()).toBe(false);
  });
});

describe('whenFree', () => {
  // 잡는 결함: 제출 중에 누른 '지시 되돌리기'가 잠금이 풀리기 전에 돌아 제출 중인 글·첨부를 바꾼다. 풀린 뒤 한 번만 돈다.
  it('runs once after the lock is released, not while it holds', async () => {
    const [locked, setLocked] = createSignal(true);
    const ran: string[] = [];
    // eslint-disable-next-line solid/reactivity -- 시험이 잠금 신호를 읽는 함수를 whenFree에 넘긴다(추적은 whenFree 안의 effect가 한다).
    whenFree(() => locked(), () => ran.push('run'));
    await flush();
    expect(ran).toEqual([]);
    setLocked(false);
    await flush();
    setLocked(true);
    setLocked(false);
    await flush();
    expect(ran).toEqual(['run']);
  });

  // 잡는 결함: 제출이 실패해 B 글이 남았는데 비었다고 읽고 A로 덮는다(비었을 때만 채운다).
  it('treats a composer as empty only without text and files', () => {
    expect(composerEmpty({ prompt: ' \n', files: [] })).toBe(true);
    expect(composerEmpty({ prompt: 'B', files: [] })).toBe(false);
    expect(composerEmpty({ prompt: '', files: [2] })).toBe(false);
  });
});
