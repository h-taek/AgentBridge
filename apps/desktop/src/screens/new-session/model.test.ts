import { describe, expect, it } from 'vitest';
import type { ModelRow } from '@ergane/ui/protocol';
import ko from '../../i18n/newSession.ko.json';
import en from '../../i18n/newSession.en.json';
import { composePrompt, firstPrompt, resolvePick, runSubmit, splitModels, type SubmitDeps } from './model';

const row = (id: string, tier: ModelRow['tier'], efforts: string[] = []): ModelRow => ({ id, tier, efforts });

describe('composePrompt', () => {
  // 잡는 결함: 공백이 든 경로를 그대로 넣으면 에이전트가 경로 둘로 읽고, 글 없이 파일만 붙였을 때 앞에 빈 줄이 남는다.
  it('quotes only paths with whitespace and puts mentions after the text', () => {
    expect(composePrompt('고쳐 줘  ', ['/a/b.png', '/a b/c.md'])).toBe('고쳐 줘\n\n@/a/b.png @"/a b/c.md"');
    expect(composePrompt('', ['/a/b.png'])).toBe('@/a/b.png');
    expect(composePrompt('글만', [])).toBe('글만');
  });
});

describe('firstPrompt', () => {
  // 잡는 결함: codex 새 세션에 붙인 그림이 `@경로` 글자로만 가고 첨부되지 않는다. 그림이 아닌 파일이나 codex의 `--image`가 쉼표에서
  // 자르는 경로를 그림으로 넘겨 잃는다. 다른 하니스의 첫 지시가 함께 바뀐다.
  it('hands images to codex as files instead of mentions', () => {
    expect(firstPrompt('codex', '고쳐 줘', ['/a/b.PNG', '/a/c.md', '/a/d,e.png'])).toEqual({ prompt: '고쳐 줘\n\n@/a/c.md @/a/d,e.png', files: ['/a/b.PNG'] });
    expect(firstPrompt('codex', '', ['/a/b.png'])).toEqual({ files: ['/a/b.png'] });
    expect(firstPrompt('opencode', '', ['/a/b.png'])).toEqual({ prompt: '@/a/b.png', files: ['/a/b.png'] });
    expect(firstPrompt('claude', '', ['/a/b.png'])).toEqual({ prompt: '@/a/b.png' });
  });
});

describe('resolvePick', () => {
  const rows = [row('off-model', 'off', ['low', 'high']), row('first', 'smart', ['low', 'high', 'xhigh']), row('second', undefined, ['low', 'medium'])];

  // 잡는 결함: 고르기 전에 첫 모델·effort를 정해 보내 하니스 자체 설정이 무시된다. 모델을 고르지 않았으면 effort를 골랐어도 보내지 않는다.
  it('decides nothing until a model is picked', () => {
    expect(resolvePick(rows, null, null)).toEqual({});
    expect(resolvePick(rows, null, 'high')).toEqual({});
    expect(resolvePick(rows, 'gone', null)).toEqual({});
  });

  // 잡는 결함: '더 많은 모델'(off)이 앞 목록에 섞이거나 골라도 쓰이지 않는다.
  it('lists off models only under more and uses them when picked', () => {
    expect(splitModels(rows).main.map((r) => r.id)).toEqual(['first', 'second']);
    expect(splitModels(rows).more.map((r) => r.id)).toEqual(['off-model']);
    expect(resolvePick(rows, 'off-model', null).model?.id).toBe('off-model');
  });

  // 잡는 결함: 앞 모델에서 고른 effort를 그대로 보내 새 모델이 못 받는 값으로 세션이 열리지 못한다.
  it('drops an effort the model does not support and falls back to high, else the highest', () => {
    expect(resolvePick(rows, 'second', 'xhigh').effort).toBe('medium');
    expect(resolvePick(rows, 'first', 'xhigh').effort).toBe('xhigh');
    expect(resolvePick(rows, 'first', null).effort).toBe('high');
    expect(resolvePick([row('plain', 'smart')], 'plain', 'high')).toEqual({ model: row('plain', 'smart'), effort: undefined });
  });
});

describe('runSubmit', () => {
  function fake(opts: { open?: boolean; id?: string | null } = {}) {
    const calls: string[] = [];
    const deps: SubmitDeps = {
      isOpen: () => opts.open ?? false,
      openWorkspace: (p) => void calls.push(`open ${p}`),
      workspaceId: async () => {
        calls.push('id');
        return opts.id === undefined ? 'ws-1' : opts.id;
      },
      startSession: (p, pending) => {
        calls.push(`start ${p} ${JSON.stringify(pending)}`);
        return 't1';
      },
    };
    return { deps, calls };
  }
  const input = (files: string[]) => ({
    folder: '/new',
    text: '시작',
    files,
    harness: 'codex' as const,
    model: 'm',
    effort: 'high',
  });

  // 잡는 결함: 새 폴더의 워크스페이스 id가 정해지기 전에 세션을 시작해 core가 거절하거나, 붙인 파일의 원래 경로가 빠진다.
  it('opens a new folder, waits for its id, then starts with the picked paths', async () => {
    const { deps, calls } = fake();
    expect(await runSubmit(deps, input(['/x/a.png']))).toEqual({ ok: true, tabId: 't1' });
    expect(calls).toEqual([
      'open /new',
      'id',
      `start /new ${JSON.stringify({ harness: 'codex', model: 'm', effort: 'high', prompt: '시작', files: ['/x/a.png'] })}`,
    ]);
  });

  // 잡는 결함: 이미 열린 워크스페이스를 다시 열거나, 파일이 있다고 id를 기다리느라 세션 시작이 늦어진다.
  it('starts at once in an open workspace even with files', async () => {
    const { deps, calls } = fake({ open: true });
    await runSubmit(deps, input(['/x/a.png']));
    expect(calls).toHaveLength(1);
    expect(calls[0]).toMatch(/^start \/new /);
  });

  // 잡는 결함: 폴더가 막혀 닫혔는데도 세션을 시작한다.
  it('does not start a session when the workspace is refused', async () => {
    const refused = fake({ id: null });
    expect(await runSubmit(refused.deps, input(['/x/a.png']))).toMatchObject({ ok: false, step: 'workspace' });
    expect(refused.calls.some((c) => c.startsWith('start'))).toBe(false);
  });
});

describe('newSession strings', () => {
  // 잡는 결함: 한쪽 언어에 키가 빠져 다른 언어 문구가 섞이거나 {0} 자리가 한쪽에만 있다.
  it('has the same keys and placeholders in ko and en', () => {
    expect(Object.keys(ko).sort()).toEqual(Object.keys(en).sort());
    const holes = (s: string) => (s.match(/\{\w+\}/g) ?? []).sort();
    for (const k of Object.keys(ko) as (keyof typeof ko)[]) expect(holes(en[k]), k).toEqual(holes(ko[k]));
  });
});
