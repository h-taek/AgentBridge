import { expect, it, vi } from 'vitest';

// 잡는 결함: 앱을 다시 연 뒤 옛 번호(t1)가 다른 탭을 가리켜 엉뚱한 탭을 조작한다. 쓰던 세션과 조작 끊기를 잊는다. 닫힌 탭의 기록이
// 쌓인다. 조작을 끊으면 에이전트가 연 탭이 사용자가 연 탭으로 바뀐다.
it('다시 연 뒤에도 탭 번호 · 쓰는 세션 · 조작 끊기가 이어지고 닫힌 탭의 번호는 다시 쓰지 않는다', async () => {
  const before = await import('./owners');
  expect(before.agentTabId('closed')).toBe('t1');
  before.agentTabId('mine');
  before.grantOpened('mine', 's');
  before.agentTabId('cut');
  before.grantOpened('cut', 's');
  before.cut('cut');
  const file = JSON.parse(JSON.stringify(before.snapshotOwners((id) => id !== 'closed')));
  expect(Object.keys(file.tabs)).toEqual(['mine', 'cut']);

  vi.resetModules();
  const after = await import('./owners');
  after.restoreOwners(file);
  expect(after.tabFromAgentId('t1')).toBeUndefined();
  expect(after.tabFromAgentId('t2')).toBe('mine');
  expect(after.ownerOf('mine')).toEqual({ sessionId: 's' });
  expect(after.openerOf('mine')).toBe('s');
  expect(after.openerOf('cut')).toBe('s');
  expect(after.isCut('cut', 's')).toBe(true);
  expect(after.agentTabId('new')).toBe('t4');
});
