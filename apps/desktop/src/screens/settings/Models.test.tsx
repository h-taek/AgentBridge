// 모델 페이지의 줄 순서와 등급 고치기. core는 가짜다.
import { describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';

const h = vi.hoisted(() => ({ sets: [] as unknown[] }));
vi.mock('../../core/client', () => ({
  request: async (method: string, params?: unknown) => {
    if (method === 'models.set') h.sets.push(params);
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

import { setModels, setTier } from './data';
import { Models } from './pages/Models';

const row = (id: string, tier?: string) => ({ id, tier, efforts: [] });
const order = (el: HTMLElement) =>
  [...el.querySelectorAll('tbody tr')].map((r) => (r.classList.contains('sep') ? '---' : `${r.querySelector('.mid')!.textContent}/${r.children[1].textContent}`));

describe('모델 페이지', () => {
  // 잡는 결함: 모델이 하니스·등록 순서대로 섞여 찾기 어렵거나, 끈(off) 모델이 쓰는 모델 사이에 끼고, 등급을 고친 뒤 화면이 몇 초 늦게 바뀐다.
  it('groups by harness then sorts by name descending, puts off models below a divider, and shows a new tier at once', async () => {
    setModels({
      harnesses: [
        { harness: 'claude', models: [row('claude-opus-5-5', 'smart'), row('claude-opus-4-6', 'off'), row('claude-fable-5-2')] },
        { harness: 'agy', models: [row('gemini-4-neon'), row('claude-opus-5-5', 'smart')] },
      ],
    } as never);
    const el = document.createElement('div');
    const dispose = render(() => <Models />, el);
    expect(order(el)).toEqual([
      'claude-opus-5-5/Claude Code',
      'claude-fable-5-2/Claude Code',
      'gemini-4-neon/Antigravity',
      'claude-opus-5-5/Antigravity',
      '---',
      'claude-opus-4-6/Claude Code',
    ]);
    await setTier('gemini-4-neon', 'off');
    expect(h.sets).toEqual([{ id: 'gemini-4-neon', tier: 'off' }]);
    expect(order(el).slice(-3)).toEqual(['---', 'claude-opus-4-6/Claude Code', 'gemini-4-neon/Antigravity']);
    dispose();
  });
});
