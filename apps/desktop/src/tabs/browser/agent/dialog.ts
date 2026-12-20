import { listen } from '@tauri-apps/api/event';
import { createSignal } from 'solid-js';
import { call } from '../../../invoke';

export interface BrowserDialog { id: string; tab: string; kind: 'alert' | 'confirm' | 'prompt'; message: string; defaultText: string | null; origin: string }
const [dialogs, setDialogs] = createSignal<BrowserDialog[]>([]);
const subscribers = new Set<(dialog: BrowserDialog) => void>();
let started: Promise<void> | undefined;
export function startDialogEvents(): Promise<void> {
  started ??= Promise.all([
    listen<BrowserDialog>('browser-dialog', ({ payload }) => {
      setDialogs((items) => [...items, payload]);
      for (const subscriber of [...subscribers]) subscriber(payload);
    }),
    listen<{ id: string }>('browser-dialog-closed', ({ payload }) => {
      setDialogs((items) => items.filter((item) => item.id !== payload.id));
    }),
  ]).then(() => undefined).catch((error) => { started = undefined; throw error; });
  return started;
}
export function dialogOf(tabId: string): BrowserDialog | undefined { return dialogs().slice().reverse().find((item) => item.tab === tabId); }
export function onDialog(fn: (dialog: BrowserDialog) => void): () => void { subscribers.add(fn); return () => subscribers.delete(fn); }
export function answerDialog(id: string, accept: boolean, text: string | null): Promise<void> {
  return call<void>('browser_dialog_answer', { id, accept, text });
}
