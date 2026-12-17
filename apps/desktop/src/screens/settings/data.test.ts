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
    if (method === 'settings.get') return { values: structuredClone(h.core), errors: [] };
    if (method === 'settings.set') {
      await new Promise((r) => setTimeout(r, 5));
      Object.assign(h.core, params!.patch);
      return null;
    }
    throw new Error(`unexpected ${method}`);
  },
}));

import { editLaunchArgs, loadCore, updateApp } from './data';
import { addToken } from './model';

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
