// 설정 자료 층: 깨진 앱 설정 파일의 쓰기 막음과, 인자 편집을 줄 세워 앞 변경을 이어 받게 하는 것. 저장소와 core는 가짜다.
import { beforeEach, describe, expect, it, vi } from 'vitest';

const h = vi.hoisted(() => ({
  blocked: new Set<string>(),
  app: { restoreWindow: true } as Record<string, unknown>,
  writes: 0,
  core: {
    'launchArgs.claude': [] as string[],
    'launchArgs.codex': [] as string[],
    'launchArgs.agy': [] as string[],
  } as Record<string, unknown>,
  // settings.get 호출마다 하나씩 꺼내 쓴다(없으면 현재 h.core). 늦은 응답을 흉내 낸다.
  gets: [] as (() => Promise<unknown>)[],
}));

vi.mock('../../app_store/api', () => ({
  isStoreBlocked: (name: string) => h.blocked.has(name),
  readAppSettings: async () => structuredClone(h.app),
  writeAppSettings: async (s: Record<string, unknown>) => {
    h.writes += 1;
    h.app = structuredClone(s);
  },
}));
vi.mock('../../core/client', () => ({
  on: () => () => {},
  onReady: () => () => {},
  request: async (method: string, params?: { patch?: Record<string, unknown> }) => {
    if (method === 'settings.get') {
      const next = h.gets.shift();
      if (next) return next();
      return { values: structuredClone(h.core), errors: [] };
    }
    if (method === 'settings.set') {
      await new Promise((r) => setTimeout(r, 5));
      Object.assign(h.core, params!.patch);
      return null;
    }
    throw new Error(`unexpected ${method}`);
  },
}));

import { coreFailure, coreReady, coreValues, editLaunchArgs, loadCore, setDevice, startSettingsData, updateApp } from './data';
import { addToken } from './model';

// 잡는 결함: 읽기를 기다리던 실행 인자 편집이, 그 사이 고른 다른 기기의 설정에 저장된다.
it('does not save an edit into another device picked while it waited', async () => {
  h.core['launchArgs.claude'] = [];
  startSettingsData();
  const edit = editLaunchArgs('claude', (cur) => addToken(cur, '--mine'));
  setDevice('mini');
  startSettingsData();
  await expect(edit).rejects.toThrow();
  expect(h.core['launchArgs.claude']).toEqual([]);
  setDevice('');
});

describe('app settings writes', () => {
  beforeEach(() => {
    h.blocked.clear();
    h.writes = 0;
  });

  // 잡는 결함: 원본을 옮기지 못한 깨진 앱 설정 파일 위에 설정이 쓰여 사용자가 고쳐 볼 원본이 사라진다.
  it('refuses to write while the app settings file is blocked', async () => {
    h.blocked.add('app-settings');

    await expect(updateApp((s) => ({ ...s, restoreWindow: false }))).rejects.toThrow();
    expect(h.writes).toBe(0);
  });
});

describe('launch argument edits', () => {
  // 잡는 결함: 인자를 연달아 더하면 두 번째 저장이 첫 저장 전 배열로 만들어져 첫 인자가 사라진다.
  it('applies two quick edits in order, the second built on the first', async () => {
    await loadCore();

    const first = editLaunchArgs('claude', (cur) => addToken(cur, '--a'));
    const second = editLaunchArgs('claude', (cur) => addToken(cur, '--b'));
    await Promise.all([first, second]);

    expect(h.core['launchArgs.claude']).toEqual(['--a', '--b']);
  });
});

describe('core reads', () => {
  beforeEach(() => {
    h.gets = [];
    h.core = { 'launchArgs.claude': ['now'], 'launchArgs.codex': [], 'launchArgs.agy': [] };
  });

  // 잡는 결함: 설정 화면을 닫고 다시 연 뒤, 앞 읽기의 늦은 응답이 새 읽기 값을 덮어 옛 값으로 입력이 열린다.
  it('ignores an older read that answers after a newer one', async () => {
    let finishOld!: (v: unknown) => void;
    h.gets = [() => new Promise((r) => (finishOld = r))];
    const old = loadCore();
    await loadCore();
    finishOld({ values: { 'launchArgs.claude': ['stale'] }, errors: [] });
    await old;

    expect(coreValues()?.['launchArgs.claude']).toEqual(['now']);
    expect(coreReady()).toBe(true);
  });

  // 잡는 결함: 새 읽기가 성공한 뒤 앞 읽기가 실패로 돌아오면 실패 표시가 남아 멀쩡한 입력이 다시 닫힌다.
  it('does not let an older failed read close the input after a newer read succeeded', async () => {
    let failOld!: (e: Error) => void;
    h.gets = [() => new Promise((_, rej) => (failOld = rej))];
    const old = loadCore();
    await loadCore();
    failOld(new Error('late'));
    await old;

    expect(coreFailure()).toBeNull();
    expect(coreReady()).toBe(true);
  });

  // 잡는 결함: 저장 대기 중에 설정을 다시 열면 아직 읽기 전이라는 이유로 인자 편집이 거절돼 친 인자가 사라진다.
  it('runs a queued edit after the screen is read again instead of dropping it', async () => {
    await loadCore();
    let finish!: (v: unknown) => void;
    h.gets = [() => new Promise((r) => (finish = r))];
    const stop = startSettingsData();

    const edit = editLaunchArgs('claude', (cur) => [...cur, '--a']);
    finish({ values: { 'launchArgs.claude': ['now'] }, errors: [] });
    await edit;

    expect(h.core['launchArgs.claude']).toEqual(['now', '--a']);
    stop();
  });
});
