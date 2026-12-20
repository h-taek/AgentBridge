import { createSignal } from 'solid-js';
import { readStore, writeStore } from '../../../app_store/api';
type Choice = 'deny' | 'once' | 'always';
export interface Approval { tabId: string; sessionId: string; origin: string; waiters: Set<(choice: Choice) => void> }
const STORE = 'browser-approved-sites';
const [pending, setPending] = createSignal<Approval[]>([]);
const [sites, setSites] = createSignal<string[]>([]);
const once = new Map<string, { origin: string; previous: string | null; active: boolean }>();
const current = new Map<string, string | null>();
const picked = new Map<string, string>();
let loaded: Promise<void> | undefined;
export function loadApprovedSites(): Promise<void> {
  loaded ??= readStore<{ sites?: string[] }>(STORE).then((data) => setSites(Array.isArray(data?.sites) ? data.sites.filter((s) => typeof s === 'string' && originOf(s) === s) : [])).then(() => undefined).catch(() => undefined);
  return loaded;
}
export const approvedSites = sites;
export async function removeApprovedSite(origin: string): Promise<void> {
  await loadApprovedSites(); setSites((items) => items.filter((item) => item !== origin)); await writeStore(STORE, { sites: sites() });
}
export function originOf(address: string): string | null {
  try { const u = new URL(address); return u.protocol === 'http:' || u.protocol === 'https:' ? u.origin : null; } catch { return null; }
}
export function pickedOrigin(tabId: string, address: string): void {
  const origin = originOf(address); if (origin) picked.set(tabId, origin); else picked.delete(tabId);
}
export function noteNavigation(tabId: string, address: string): void {
  const origin = originOf(address);
  current.set(tabId, origin);
  const grant = once.get(tabId);
  if (grant) {
    if (origin === grant.origin) grant.active = true;
    else if (grant.active || origin !== grant.previous) once.delete(tabId);
  }
  if (picked.get(tabId) !== origin) picked.delete(tabId);
}
export function approvalFor(tabId: string): Approval | undefined { return pending().find((item) => item.tabId === tabId); }
export function answerApproval(tabId: string, choice: Choice): void {
  const item = approvalFor(tabId); if (!item) return;
  setPending((items) => items.filter((entry) => entry !== item));
  if (choice === 'once') { const previous = current.get(tabId) ?? null; once.set(tabId, { origin: item.origin, previous, active: previous === item.origin }); }
  if (choice === 'always') { setSites((items) => [...new Set([...items, item.origin])]); void writeStore(STORE, { sites: sites() }).catch(() => undefined); }
  for (const resolve of item.waiters) resolve(choice);
  item.waiters.clear();
}
export async function checkApproval(tabId: string, sessionId: string, address: string, batch: boolean, deadline?: number): Promise<void> {
  const origin = originOf(address); if (!origin) return;
  const host = new URL(origin).hostname; if (['localhost', '127.0.0.1', '[::1]'].includes(host)) return;
  await loadApprovedSites();
  if (picked.get(tabId) === origin || once.get(tabId)?.origin === origin || sites().includes(origin)) return;
  const choice = await new Promise<Choice | 'timeout'>((resolve) => {
    let item = pending().find((entry) => entry.tabId === tabId && entry.origin === origin);
    if (!item) {
      item = { tabId, sessionId, origin, waiters: new Set() };
      setPending((items) => [...items, item!]);
    }
    const waiters = item.waiters;
    const remaining = deadline === undefined ? (batch ? 117_000 : 27_000) : Math.max(0, deadline - Date.now());
    const waiter = (value: Choice) => { clearTimeout(timer); resolve(value); };
    const timer = setTimeout(() => { waiters.delete(waiter); resolve('timeout'); }, remaining);
    waiters.add(waiter);
  });
  if (choice === 'timeout') throw new Error(`${origin} 허용을 기다리다 시간이 다 됐다.`);
  if (choice === 'deny') throw new Error(`${origin}는 사용자가 허용하지 않았다.`);
}
