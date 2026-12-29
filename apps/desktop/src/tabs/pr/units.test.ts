// PR 탭의 순수 규칙: 병합을 끄는 조건, 상대 시각, 탭 복원.
import { describe, expect, it } from 'vitest';
import type { PrDetail } from '../../panels/github/api';
import { ago } from './ago';
import kind from './index';
import { mergeBlock } from './merge';

const base: Pick<PrDetail, 'state' | 'draft' | 'checks' | 'mergeable'> = {
  state: 'open',
  draft: false,
  checks: 'passed',
  mergeable: 'mergeable',
};

describe('mergeBlock', () => {
  // 잡는 결함: 검사 실패·충돌에서 병합 단추가 켜져 있거나, 아직 도는 검사·GitHub가 계산 중인 충돌 여부까지 막아 병합이 안 된다.
  it('blocks closed, merged, draft, failed-check and conflicting PRs but not pending or unknown ones', () => {
    expect(mergeBlock(base)).toBeNull();
    expect(mergeBlock({ ...base, checks: 'none' })).toBeNull();
    expect(mergeBlock({ ...base, checks: 'pending' })).toBeNull();
    expect(mergeBlock({ ...base, mergeable: 'unknown' })).toBeNull();
    expect(mergeBlock({ ...base, checks: 'failed' })).toBe('merge.checksFailed');
    expect(mergeBlock({ ...base, checks: 'unreadable' })).toBe('merge.checksUnreadable');
    expect(mergeBlock({ ...base, mergeable: 'conflicting' })).toBe('merge.conflict');
    expect(mergeBlock({ ...base, draft: true })).toBe('merge.draft');
    expect(mergeBlock({ ...base, state: 'closed' })).toBe('merge.closed');
    // 이유는 하나만 보인다: 합쳐진 PR이 충돌·검사 실패 표시를 같이 달고 있어도 '이미 합쳐짐'이 먼저다.
    expect(mergeBlock({ ...base, state: 'merged', checks: 'failed', mergeable: 'conflicting' })).toBe('merge.merged');
  });
});

describe('ago', () => {
  const NOW = Date.parse('2026-12-17T12:00:00Z');
  // 잡는 결함: 단위 경계에서 한 단위 어긋나거나(59분 ↔ 1시간), 시계가 어긋나 미래 시각이면 '-3분 후' 같은 글이 나온다.
  it('picks the largest unit that fits and treats future times as now', () => {
    const en = (iso: string) => ago(iso, NOW, 'en');
    expect(en('2026-12-17T11:59:30Z')).toBe('now');
    expect(en('2026-12-17T11:59:00Z')).toBe('1 minute ago');
    expect(en('2026-12-17T11:01:00Z')).toBe('59 minutes ago');
    expect(en('2026-12-17T10:00:00Z')).toBe('2 hours ago');
    expect(en('2026-12-16T12:00:00Z')).toBe('yesterday');
    expect(en('2026-12-10T12:00:00Z')).toBe('7 days ago');
    expect(en('2026-12-17T12:05:00Z')).toBe('now');
    expect(en('not a date')).toBe('');
    expect(ago('2026-12-17T10:00:00Z', NOW, 'ko')).toBe('2시간 전');
  });
});

describe('PR tab kind', () => {
  // 잡는 결함: 저장된 탭 데이터가 깨졌을 때(번호가 글자, 폴더 없음) 열려서 빈 PR을 읽으러 간다. 제목은 없어도 되살린다.
  it('restores only tabs that have a folder and an integer number', () => {
    expect(kind.restore({ cwd: '/ws', number: 7, repo: 'o/r', title: 'x' })).toEqual({ cwd: '/ws', number: 7, repo: 'o/r', title: 'x' });
    expect(kind.restore({ cwd: '/ws', number: 7 })).toEqual({ cwd: '/ws', number: 7, repo: undefined, title: undefined });
    for (const bad of [null, {}, { cwd: '/ws', number: '7' }, { cwd: '/ws', number: 7.5 }, { cwd: '', number: 7 }, { number: 7 }]) {
      expect(kind.restore(bad), JSON.stringify(bad)).toBeNull();
    }
  });
});
