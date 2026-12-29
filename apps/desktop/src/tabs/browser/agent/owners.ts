// 브라우저 탭을 어느 세션이 쓰는지(spec/02 6.10절). 앱을 다시 열어도 남는다(ownersStore.ts).
import { createSignal } from 'solid-js';

export interface AgentOwner { sessionId: string }
const owners = new Map<string, ReturnType<typeof createSignal<AgentOwner | undefined>>>();
const ids = new Map<string, string>();
const tabs = new Map<string, string>();
/** 탭을 `browser open`으로 연 세션. 쓰는 세션이 바뀌거나 끊겨도 남는다. 없으면 사용자가 연 탭이다. */
const openers = new Map<string, string>();
/** 사용자가 조작을 끊은 세션들. */
const cuts = new Map<string, Set<string>>();
let next = 1;

let changed: () => void = () => undefined;
/** 바뀔 때마다 부를 함수(저장). */
export function onOwnersChange(fn: () => void): void { changed = fn; }

function ownerSignal(tabId: string) {
  let signal = owners.get(tabId);
  if (!signal) {
    signal = createSignal<AgentOwner | undefined>();
    owners.set(tabId, signal);
  }
  return signal;
}
export function ownerOf(tabId: string): AgentOwner | undefined { return ownerSignal(tabId)[0](); }
export function openerOf(tabId: string): string | undefined { return openers.get(tabId); }
/** 세션이 새로 연 탭이다. 그 세션이 쓴다. */
export function grantOpened(tabId: string, sessionId: string): void { openers.set(tabId, sessionId); grant(tabId, { sessionId }); }
/** 탭을 그 세션에 맡긴다. 그 세션의 조작 끊기는 풀린다. */
export function grant(tabId: string, owner: AgentOwner): void {
  ownerSignal(tabId)[1](owner);
  cuts.get(tabId)?.delete(owner.sessionId);
  changed();
}

const cutListeners = new Set<(tabId: string) => void>();
/** 사용자가 이 탭의 조작을 끊었다(spec/02 6.10절 '조작 끊기'). 돌던 명령이 끝나고, 그 세션은 이 탭을 다루지 못한다. */
export function cut(tabId: string): void {
  const sessionId = ownerOf(tabId)?.sessionId;
  if (sessionId) cuts.set(tabId, (cuts.get(tabId) ?? new Set()).add(sessionId));
  ownerSignal(tabId)[1](undefined);
  for (const fn of cutListeners) fn(tabId);
  changed();
}
export function isCut(tabId: string, sessionId: string): boolean { return cuts.get(tabId)?.has(sessionId) ?? false; }
/** 조작 끊기를 듣는다(돌던 명령이 그 자리에서 끝나게). 돌려받은 함수로 그만둔다. */
export function onCut(fn: (tabId: string) => void): () => void {
  cutListeners.add(fn);
  return () => cutListeners.delete(fn);
}
export function agentTabId(tabId: string): string {
  let id = ids.get(tabId);
  if (!id) { id = `t${next++}`; ids.set(tabId, id); tabs.set(id, tabId); changed(); }
  return id;
}
export function tabFromAgentId(id: string): string | undefined { return tabs.get(id); }

const wakes = new Map<string, ReturnType<typeof createSignal<boolean>>>();
function wakeSignal(tabId: string) {
  let signal = wakes.get(tabId);
  if (!signal) { signal = createSignal(false); wakes.set(tabId, signal); }
  return signal;
}
/** 에이전트가 이 탭을 다룬다. 가려져 있어도 페이지를 열고, 마지막 명령 뒤 LIVE_MS 동안 페이지를 계속 그린다. */
export function wake(tabId: string): void {
  wakeSignal(tabId)[1](true);
  setLive((m) => (m.has(tabId) ? m : new Set(m).add(tabId)));
  clearTimeout(liveTimers.get(tabId));
  liveTimers.set(tabId, setTimeout(() => {
    liveTimers.delete(tabId);
    setLive((m) => new Set([...m].filter((id) => id !== tabId)));
  }, LIVE_MS));
}
export function isAwake(tabId: string): boolean { return wakeSignal(tabId)[0](); }

export const LIVE_MS = 5 * 60_000;
const liveTimers = new Map<string, ReturnType<typeof setTimeout>>();
const [live, setLive] = createSignal<ReadonlySet<string>>(new Set());
/** 가려져 있어도 페이지를 그려야 하는 탭이다. */
export function isLive(tabId: string): boolean { return live().has(tabId); }

export interface OwnersFile { next: number; tabs: Record<string, { id: string; owner?: AgentOwner; openedBy?: string; cut?: string[] }> }
/** 저장할 내용. `exists`가 거짓인 탭(닫힌 탭)은 뺀다. 번호는 다시 쓰지 않는다. */
export function snapshotOwners(exists: (tabId: string) => boolean): OwnersFile {
  const out: OwnersFile = { next, tabs: {} };
  for (const [tabId, id] of ids) {
    if (!exists(tabId)) continue;
    const owner = ownerOf(tabId);
    const openedBy = openers.get(tabId);
    const cut = [...(cuts.get(tabId) ?? [])];
    out.tabs[tabId] = { id, ...(owner ? { owner } : {}), ...(openedBy ? { openedBy } : {}), ...(cut.length ? { cut } : {}) };
  }
  return out;
}
/** 저장된 내용을 되살린다. 그 사이 새로 번호를 받은 탭은 건드리지 않는다. */
export function restoreOwners(file: OwnersFile | null): void {
  for (const [tabId, saved] of Object.entries(file?.tabs ?? {})) {
    if (ids.has(tabId) || tabs.has(saved.id)) continue;
    ids.set(tabId, saved.id);
    tabs.set(saved.id, tabId);
    if (saved.owner) ownerSignal(tabId)[1](saved.owner);
    if (saved.openedBy) openers.set(tabId, saved.openedBy);
    if (saved.cut) cuts.set(tabId, new Set(saved.cut));
  }
  next = Math.max(next, file?.next ?? 1);
}
