// 에이전트 페이지의 실행 인자 편집. core는 가짜지만 설정 파일처럼 쓰기·다시 읽기를 흉내 낸다.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';

const h = vi.hoisted(() => ({
  core: {} as Record<string, unknown>,
  sets: [] as unknown[],
  hold: null as null | Promise<void>,
  failSet: false,
}));

vi.mock('../../core/client', () => ({
  request: async (method: string, params?: { patch?: Record<string, unknown> }) => {
    if (method === 'settings.get') {
      if (h.hold) await h.hold;
      return { values: structuredClone(h.core), errors: [] };
    }
    if (method === 'settings.set') {
      if (h.failSet) throw new Error('disk full');
      h.sets.push(params!.patch);
      await new Promise((r) => setTimeout(r, 2));
      Object.assign(h.core, params!.patch);
      return null;
    }
    return null;
  },
  on: () => () => {},
  onReady: () => () => {},
}));
vi.mock('../../app_store/api', () => ({
  isStoreBlocked: () => false,
  readAppSettings: async () => ({}),
  writeAppSettings: async () => {},
}));

import { loadCore, startSettingsData } from './data';
import { Agents } from './pages/Agents';

const base = {
  'refine.policy': 'active',
  'refine.priorityOrder': ['agy', 'codex', 'claude'],
  'refine.fixedCli': 'agy',
  'turns.assistantDetail': 'compact',
  'memory.maxArchiveSnapshots': 15,
  'launchArgs.claude': [],
  'launchArgs.codex': [],
  'launchArgs.agy': [],
};

const flush = () => new Promise((r) => setTimeout(r, 30));
const block = (h: string) => document.querySelector(`[data-probe="settings.args.${h}"]`)!;
const argInput = () => block('claude').querySelector<HTMLInputElement>('input')!;
let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  dispose = undefined;
  h.hold = null;
  h.failSet = false;
});

describe('launch argument chips', () => {
  beforeEach(async () => {
    h.core = { ...base, 'launchArgs.codex': ['-c', 'a', '-c', 'b'] };
    h.sets = [];
    await loadCore();
    dispose = render(() => <Agents />, document.body);
  });

  // 잡는 결함: 같은 인자가 여럿일 때 뒤의 칩을 빼도 앞의 같은 값이 지워져 인자의 순서·짝이 바뀐다.
  it('removes the chip that was clicked, even when an equal argument sits before it', async () => {
    block('codex').querySelectorAll<HTMLButtonElement>('.tx')[2].click();
    await flush();

    expect(h.core['launchArgs.codex']).toEqual(['-c', 'a', 'b']);
  });

  // 잡는 결함: 앞 편집으로 자리가 바뀐 뒤에 옛 위치로 뺀 칩이, 그 자리에 있는 다른 인자를 지운다.
  it('drops a removal whose chip has moved since the screen was drawn', async () => {
    const chips = block('codex').querySelectorAll<HTMLButtonElement>('.tx');
    chips[0].click();
    chips[2].click();
    await flush();

    expect(h.core['launchArgs.codex']).toEqual(['a', '-c', 'b']);
    expect(h.sets).toHaveLength(1);
  });
});

describe('launch argument input on reopen', () => {
  // 잡는 결함: 설정 화면을 다시 열면 앞 화면의 값이 남아 새 읽기가 끝나기 전에 입력이 열린다.
  it('closes again when the screen opens, until the core settings are read again', async () => {
    h.core = { ...base };
    h.sets = [];
    await loadCore();
    let release!: () => void;
    h.hold = new Promise<void>((r) => (release = r));
    const stop = startSettingsData();
    dispose = render(() => <Agents />, document.body);
    expect(argInput().disabled).toBe(true);

    release();
    await flush();

    expect(argInput().disabled).toBe(false);
    stop();
  });

  // 잡는 결함: 인자를 치고 Enter를 눌렀는데 저장하지 못하면(읽기 시한 초과·쓰기 실패) 입력칸은 이미 비어 있어 친 글이 사라진다.
  it('puts the typed argument back into the input when saving it fails, unless something newer was typed', async () => {
    h.core = { ...base };
    await loadCore();
    dispose = render(() => <Agents />, document.body);
    await flush();
    h.failSet = true;
    const type = (text: string, key = 'Enter') => {
      argInput().value = text;
      argInput().dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }));
    };
    type('--model x');
    expect(argInput().value).toBe(''); // 누르는 순간 비운다
    await flush();
    expect(argInput().value).toBe('--model x');

    // 그 사이 새로 친 글이 있으면 덮어쓰지 않는다.
    type('--second');
    argInput().value = '--newer';
    await flush();
    expect(argInput().value).toBe('--newer');
  });
});
