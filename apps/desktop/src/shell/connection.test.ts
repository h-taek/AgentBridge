// 연결 상태별 화면. 연결은 가짜 신호다.
import { createSignal } from 'solid-js';
import { expect, it, vi } from 'vitest';
import type { ConnState } from '../core/link';
import { overlayState } from '../overlays';
import { startConnectionScreens } from './connection';

const fake = vi.hoisted(() => ({ conn: (): unknown => null }));
vi.mock('../core/client', () => ({ conn: () => fake.conn(), answerReplace: vi.fn(), request: vi.fn() }));

// 잡는 결함: AgentBridge 창이 없어져 데이터를 옮긴 뒤에도 '다시 로드하라'는 안내가 남는다.
it('closes the old-windows notice once the wait is over', async () => {
  const [conn, setConn] = createSignal<{ state: ConnState; epoch: number }>({ state: 'connecting', epoch: 0 });
  fake.conn = conn;
  const stop = startConnectionScreens();
  setConn({ state: 'old-windows', epoch: 0 });
  await vi.waitFor(() => expect(overlayState.toasts()).toHaveLength(1));
  setConn({ state: 'ready', epoch: 1 });
  await vi.waitFor(() => expect(overlayState.toasts()).toHaveLength(0));
  stop();
});
