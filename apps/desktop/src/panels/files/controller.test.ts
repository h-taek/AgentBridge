// 파일 트리 상태가 워크스페이스 열고 닫기·새 세션 화면·활성 편집기 추적을 따라가는 일. fs·core 연결·Tauri는 가짜다.
import { describe, expect, it, vi } from 'vitest';
import type { FsChanges, FsEntry } from './api';

const disk = new Map<string, FsEntry[]>();
const slow = new Map<string, Promise<void>>();
const listeners = new Set<(c: FsChanges) => void>();

vi.mock('./api', () => ({
  fsList: async (dir: string) => {
    await slow.get(dir);
    const list = disk.get(dir);
    if (!list) throw new Error(`no ${dir}`);
    return list;
  },
  fsCreate: async () => undefined,
  fsRename: async () => undefined,
  fsReveal: async () => undefined,
  fsTrash: async () => undefined,
  onFsChanges: (fn: (c: FsChanges) => void) => {
    listeners.add(fn);
    return () => listeners.delete(fn);
  },
}));
vi.mock('./roots', () => ({
  rootsOf: (p: string) => [p],
  addRoots: async () => undefined,
  removeRoot: async () => undefined,
  sectionsOf: () => [],
  followMoves: async () => undefined,
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: async () => null }));
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => undefined }));
vi.mock('../../overlays', () => ({ toast: async () => null, confirm: async () => null }));
vi.mock('../../shell/actions', () => ({ copyText: async () => undefined }));
vi.mock('../../core/client', () => ({
  request: async () => [],
  on: () => () => undefined,
  onReady: () => () => undefined,
  onWorkspaces: () => () => undefined,
  setWorkspaces: async () => ({ workspaces: [] }),
}));
vi.mock('../../app_store/api', () => ({
  readAppSettings: async () => ({}),
  readWindowState: async () => null,
  writeWindowState: async () => undefined,
}));

const store = await import('../../state/store');
const { treeFor } = await import('./controller');

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};
const dir = (path: string): FsEntry => ({ name: path.slice(path.lastIndexOf('/') + 1), path, isDir: true, isSymlink: false });
const file = (path: string): FsEntry => ({ ...dir(path), isDir: false });

describe('file tree state', () => {
  // 잡는 결함: 닫은 워크스페이스의 트리가 감시 알림을 계속 받고 옛 목록을 쥐고 있다가, 다시 열면 그동안 바뀐 디스크 대신 옛
  // 목록을 보인다(닫힌 동안은 감시하지 않는다).
  it('drops a closed workspace listing and reloads its open folders when reopened', async () => {
    disk.set('/w', [dir('/w/a')]);
    disk.set('/w/a', [file('/w/a/old.ts')]);
    store.openWorkspace('/w');
    const tree = treeFor('/w');
    await tree.load('/w');
    await tree.expand('/w/a');
    expect(tree.data.children['/w/a']?.map((e) => e.name)).toEqual(['old.ts']);

    store.closeWorkspace('/w');
    await settle();
    const heard = listeners.size;
    disk.set('/w/a', [file('/w/a/new.ts')]);
    store.openWorkspace('/w');
    await settle();
    expect(tree.data.children['/w/a']?.map((e) => e.name)).toEqual(['new.ts']);
    expect(listeners.size).toBeGreaterThan(heard);
  });

  // 잡는 결함: 새 세션 화면에서 열린 워크스페이스 폴더를 고르면 그 워크스페이스의 편집 가능한 트리가 그대로 나와 새 세션 화면에서
  // 파일을 만들고 지운다.
  it('shows a read-only preview on the new session screen even for an open workspace', async () => {
    disk.set('/p', []);
    store.openWorkspace('/p');
    expect(treeFor('/p').preview()).toBe(false);
    store.openNewSession();
    store.setNewSessionFolder('/p');
    expect(treeFor('/p').preview()).toBe(true);
    store.setCenter({ kind: 'tabs' } as never);
  });

  // 잡는 결함: 워크스페이스를 닫는 동안 걸려 있던 목록 읽기가 닫은 뒤에 도착해 버린 목록을 다시 채운다.
  it('drops a listing that arrives after the workspace closed', async () => {
    disk.set('/c', [dir('/c/a')]);
    disk.set('/c/a', [file('/c/a/x.ts')]);
    store.openWorkspace('/c');
    const tree = treeFor('/c');
    await tree.load('/c');
    let release!: () => void;
    slow.set('/c/a', new Promise<void>((r) => (release = r)));
    const loading = tree.expand('/c/a');
    store.closeWorkspace('/c');
    await settle();
    release();
    await loading;
    await settle();
    expect(tree.data.children['/c/a']).toBeUndefined();
    slow.delete('/c/a');
  });

  // 잡는 결함: 감시가 넘쳐 '다시 읽어라'로 접힌 폴더의 목록을 버렸는데, 그 전에 나간 그 폴더의 목록 읽기가 늦게 도착해 옛
  // 목록을 다시 채운다(펼칠 때 새로 읽지 않는다).
  it('drops a listing in flight for a folder a rescan dropped', async () => {
    disk.set('/e', [dir('/e/a')]);
    disk.set('/e/a', [file('/e/a/old.ts')]);
    store.openWorkspace('/e');
    const tree = treeFor('/e');
    await tree.load('/e');
    await tree.expand('/e/a');
    tree.collapse(['/e/a']);
    let release!: () => void;
    slow.set('/e/a', new Promise<void>((r) => (release = r)));
    const stale = tree.load('/e/a', true);
    for (const l of [...listeners]) l({ workspacePath: '/e', changes: [{ path: '/e', kind: 'rescan' }] });
    await settle();
    release();
    await stale;
    await settle();
    expect(tree.data.children['/e/a']).toBeUndefined();
    slow.delete('/e/a');
  });

  // 잡는 결함: 폴더가 지워지거나 파일로 바뀌어 목록을 버렸는데, 그 전에 나간 그 폴더(와 그 아래)의 목록 읽기가 늦게 도착해
  // 없어진 폴더의 옛 목록을 다시 채운다.
  it('drops a listing in flight under a path that was removed or changed kind', async () => {
    disk.set('/k', [dir('/k/a'), dir('/k/b')]);
    disk.set('/k/a', [dir('/k/a/deep')]);
    disk.set('/k/a/deep', [file('/k/a/deep/old.ts')]);
    disk.set('/k/b', [file('/k/b/old.ts')]);
    store.openWorkspace('/k');
    const tree = treeFor('/k');
    await tree.load('/k');
    await tree.expand('/k/a');
    await tree.expand('/k/b');
    const emit = (changes: FsChanges['changes']) => {
      for (const l of [...listeners]) l({ workspacePath: '/k', changes });
    };
    const releases: (() => void)[] = [];
    for (const d of ['/k/a/deep', '/k/b']) slow.set(d, new Promise<void>((r) => releases.push(r)));
    const stale = [tree.load('/k/a/deep', true), tree.load('/k/b', true)];
    emit([{ path: '/k/a', kind: 'remove' }]); // 지워짐: 그 아래 읽기도 무효
    emit([{ path: '/k/b', kind: 'create', isDir: false }]); // 폴더가 파일로 바뀜
    await settle();
    releases.forEach((r) => r());
    await Promise.all(stale);
    await settle();
    expect(tree.data.children['/k/a/deep']).toBeUndefined();
    expect(tree.data.children['/k/b']).toBeUndefined();
    slow.delete('/k/a/deep');
    slow.delete('/k/b');
  });

  // 잡는 결함: 활성 편집기를 빠르게 바꾸면 먼저 시작해 늦게 끝난 따라가기가 나중 파일의 선택을 덮는다.
  it('lets the latest reveal win the selection', async () => {
    disk.set('/v', [dir('/v/a'), dir('/v/b')]);
    disk.set('/v/a', [file('/v/a/x.ts')]);
    disk.set('/v/b', [file('/v/b/y.ts')]);
    store.openWorkspace('/v');
    const tree = treeFor('/v');
    let release!: () => void;
    slow.set('/v/a', new Promise<void>((r) => (release = r)));
    const first = tree.reveal('/v/a/x.ts');
    await tree.reveal('/v/b/y.ts');
    release();
    await first;
    expect(tree.selected()).toBe('/v/b/y.ts');
  });
});
