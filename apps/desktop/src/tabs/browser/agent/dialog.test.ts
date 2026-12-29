import { expect, it, vi } from 'vitest';
const m = vi.hoisted(() => ({ listeners: new Map<string, (event: { payload: any }) => void>(), call: vi.fn() }));
vi.mock('@tauri-apps/api/event', () => ({ listen: async (name: string, fn: (event: { payload: any }) => void) => { m.listeners.set(name, fn); return () => {}; } }));
vi.mock('../../../invoke', () => ({ call: m.call }));
import { answerDialog, dialogOf, startDialogEvents } from './dialog';

it('답변 호출 뒤에는 유지하고 닫힘 이벤트로만 상태를 지운다', async () => {
  await startDialogEvents();
  m.listeners.get('browser-dialog')!({ payload: { id: 'd1', tab: 'tab1', kind: 'prompt', message: '이름', defaultText: '기본', origin: 'https://example.com' } });
  expect(dialogOf('tab1')?.id).toBe('d1');
  await answerDialog('d1', true, '입력');
  expect(m.call).toHaveBeenCalledWith('browser_dialog_answer', { id: 'd1', accept: true, text: '입력' });
  expect(dialogOf('tab1')?.id).toBe('d1');
  m.listeners.get('browser-dialog-closed')!({ payload: { id: 'd1' } });
  expect(dialogOf('tab1')).toBeUndefined();
});
