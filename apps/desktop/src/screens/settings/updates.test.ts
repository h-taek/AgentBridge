// 자동 업데이트 설정. 앱 저장소와 백엔드 명령은 가짜다.
import { expect, it, vi } from 'vitest';

const h = vi.hoisted(() => ({ read: async (): Promise<unknown> => ({}), auto: null as boolean | null }));
vi.mock('../../app_store/api', () => ({ readAppSettings: () => h.read() }));
vi.mock('../../invoke', () => ({ call: async (_cmd: string, args: { on: boolean }) => void (h.auto = args.on) }));

import { bootUpdates } from './updates';

// 잡는 결함: 자동 업데이트를 꺼 두었는데 앱을 다시 켜면 확인하고 설치한다. 설정 파일을 못 읽으면 업데이트가 영영 멈춘다(spec/02 6.11절).
it('applies the saved choice on launch and falls back to on', async () => {
  h.read = async () => ({ autoUpdate: false });
  bootUpdates();
  await vi.waitFor(() => expect(h.auto).toBe(false));
  h.read = async () => Promise.reject(new Error('broken'));
  bootUpdates();
  await vi.waitFor(() => expect(h.auto).toBe(true));
});
