// 원격 localhost의 포트 바꾸기. 잇기는 백엔드가 하고 여기는 주소만 본다.
import { expect, it, vi } from 'vitest';

vi.mock('../invoke', () => ({ call: async (_c: string, a: { port: number }) => (a.port === 5173 ? 61000 : a.port) }));
const { missingPort, reach, toLocal, toRemote } = await import('./ports');

// 잡는 결함: 원격 프로젝트의 탭이 이 기기의 개발 서버를 연다. 빈 포트로 이은 주소가 탭에 적혀, 앱을 다시 켜면 없는 원격 포트를 연다.
it('원격 localhost는 이은 포트로 열고, 적어 두는 주소는 원격의 포트다', async () => {
  expect(missingPort('mini', 'http://localhost:5173/a')).toBe(5173);
  expect(await reach('mini', 'http://localhost:5173/a?x=1')).toBe('http://localhost:61000/a?x=1');
  expect(toRemote('mini', 'http://localhost:61000/b')).toBe('http://localhost:5173/b');
  // 다른 기기와 이 기기의 탭, 바깥 주소는 그대로다.
  expect(missingPort('studio', 'http://localhost:5173/')).toBe(5173);
  expect([missingPort('', 'http://localhost:5173/'), toLocal('', 'http://localhost:5173/')]).toEqual([null, 'http://localhost:5173/']);
  expect(missingPort('mini', 'https://example.com:5173/')).toBeNull();
});
