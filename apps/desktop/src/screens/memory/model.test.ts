import { describe, expect, it } from 'vitest';
import type { MemoryEntry } from '@agentbridge/ui/protocol';
import { groupEntries, titleOf } from './model';

const entry = (name: string, type: MemoryEntry['type'], pinned = false): MemoryEntry => ({
  name,
  description: '',
  type,
  pinned,
  path: `/docs/${name}.md`,
});

describe('titleOf', () => {
  it('기억 이름의 하이픈을 공백으로 바꾼다', () => {
    expect(titleOf('판단-기준은-미래-구조-정합성')).toBe('판단 기준은 미래 구조 정합성');
  });
});

describe('groupEntries', () => {
  it('고정된 기억은 고정 묶음에만 들어가고 같은 유형 묶음에 다시 들어가지 않는다', () => {
    const groups = groupEntries([entry('pinned-fb', 'feedback', true), entry('plain-fb', 'feedback')]);
    expect(groups.map((g) => [g.key, g.entries.map((x) => x.name)])).toEqual([
      ['pinned', ['pinned-fb']],
      ['feedback', ['plain-fb']],
    ]);
  });

  it('묶음은 사용자, 피드백, 프로젝트, 참고 순서로 놓는다', () => {
    const groups = groupEntries([
      entry('r', 'reference'),
      entry('p', 'project'),
      entry('f', 'feedback'),
      entry('u', 'user'),
    ]);
    expect(groups.map((g) => g.key)).toEqual(['user', 'feedback', 'project', 'reference']);
  });

  it('기억이 없는 묶음은 만들지 않는다', () => {
    expect(groupEntries([entry('f', 'feedback')]).map((g) => g.key)).toEqual(['feedback']);
  });
});
