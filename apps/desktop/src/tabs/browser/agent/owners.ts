import { createSignal } from 'solid-js';

export interface AgentOwner { sessionId: string }
const owners = new Map<string, ReturnType<typeof createSignal<AgentOwner | undefined>>>();
const ids = new Map<string, string>();
const tabs = new Map<string, string>();
let next = 1;

function ownerSignal(tabId: string) {
  let signal = owners.get(tabId);
  if (!signal) {
    signal = createSignal<AgentOwner | undefined>();
    owners.set(tabId, signal);
  }
  return signal;
}
export function ownerOf(tabId: string): AgentOwner | undefined { return ownerSignal(tabId)[0](); }
export function grant(tabId: string, owner: AgentOwner): void { ownerSignal(tabId)[1](owner); }

const cutListeners = new Set<(tabId: string) => void>();
/** 사용자가 이 탭의 조작을 끊었다(spec/02 6.10절 '조작 끊기'). 돌던 명령이 끝나고, 그 세션은 이 탭을 다루지 못한다. */
export function cut(tabId: string): void {
  ownerSignal(tabId)[1](undefined);
  for (const fn of cutListeners) fn(tabId);
}
/** 조작 끊기를 듣는다(돌던 명령이 그 자리에서 끝나게). 돌려받은 함수로 그만둔다. */
export function onCut(fn: (tabId: string) => void): () => void {
  cutListeners.add(fn);
  return () => cutListeners.delete(fn);
}
export function agentTabId(tabId: string): string {
  let id = ids.get(tabId);
  if (!id) { id = `t${next++}`; ids.set(tabId, id); tabs.set(id, tabId); }
  return id;
}
export function tabFromAgentId(id: string): string | undefined { return tabs.get(id); }
