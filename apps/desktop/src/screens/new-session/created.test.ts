import { describe, expect, it } from 'vitest';
import type { Tab } from '../../state/model';
import { createState, newPendingTab } from './created';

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
