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
export function agentTabId(tabId: string): string {
  let id = ids.get(tabId);
  if (!id) { id = `t${next++}`; ids.set(tabId, id); tabs.set(id, tabId); }
  return id;
}
export function tabFromAgentId(id: string): string | undefined { return tabs.get(id); }
