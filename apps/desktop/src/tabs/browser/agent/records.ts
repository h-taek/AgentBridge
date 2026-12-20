import type { ConsoleRecord, NetworkRecord } from '../page/format';

const records = new Map<string, Array<ConsoleRecord | NetworkRecord>>();
export function pushRecord(tabId: string, rec: ConsoleRecord | NetworkRecord): void {
  const list = records.get(tabId) ?? [];
  list.push(rec);
  records.set(tabId, list);
}
export function resetRecords(tabId: string): void { records.delete(tabId); }
export function recordsOf(tabId: string): readonly (ConsoleRecord | NetworkRecord)[] { return records.get(tabId) ?? []; }
