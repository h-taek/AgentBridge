import { createSignal } from 'solid-js';

export interface AgentSummary { sessionId: string; text: string }
const summaries = new Map<string, ReturnType<typeof createSignal<AgentSummary | undefined>>>();
function signal(tabId: string) {
  let value = summaries.get(tabId);
  if (!value) { value = createSignal<AgentSummary | undefined>(); summaries.set(tabId, value); }
  return value;
}
export function summaryOf(tabId: string): AgentSummary | undefined { return signal(tabId)[0](); }
export function setSummary(tabId: string, sessionId: string, text: string | undefined): void {
  signal(tabId)[1](text === undefined || text === '' ? undefined : { sessionId, text });
}
