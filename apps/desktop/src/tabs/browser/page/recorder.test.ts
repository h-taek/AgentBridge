import { afterAll, beforeAll, beforeEach, expect, it, vi } from 'vitest';
import { installRecorder } from './recorder';

const records: Array<Record<string, unknown>> = [];
const originalLog = vi.fn();
const fetchOriginal = vi.fn();
let observerCallback: (list: { getEntries: () => unknown[] }) => void;
let observed: unknown;
class FakeObserver {
  constructor(callback: typeof observerCallback) { observerCallback = callback; }
  observe(options: unknown) { observed = options; }
}
// open/send는 프로토타입에 있어야 실제 XHR과 같이 감싸진다.
class MockXHR extends EventTarget {
  status = 201;
  open(_method: string, _url: string) { /* 브라우저 동작 */ }
  send() { /* 브라우저 동작 */ }
  getResponseHeader() { return '12'; }
}
const originalConsoleLog = console.log;
const onRecord = (e: Event) => records.push(JSON.parse((e as CustomEvent<string>).detail) as Record<string, unknown>);
beforeAll(() => {
  vi.stubGlobal('fetch', fetchOriginal);
  vi.stubGlobal('XMLHttpRequest', MockXHR);
  vi.stubGlobal('PerformanceObserver', FakeObserver);
  console.log = originalLog;
  document.addEventListener('agentbridge-rec', onRecord);
  installRecorder();
});
beforeEach(() => { records.length = 0; fetchOriginal.mockReset(); originalLog.mockClear(); });
afterAll(() => {
  document.removeEventListener('agentbridge-rec', onRecord);
  console.log = originalConsoleLog;
  vi.unstubAllGlobals();
});

// 잡는 결함: 콘솔 호출이 기록되지 않거나 원래 출력이 사라진다.
it('records console output and calls the original console', () => {
  console.log('hello', 7);
  expect(originalLog).toHaveBeenCalledWith('hello', 7);
  expect(records[0]).toMatchObject({ kind: 'console', level: 'log', text: 'hello 7', source: expect.any(String), t: expect.any(Number) });
});

// 잡는 결함: fetch 응답 정보가 빠지거나 인증 값이 기록에 그대로 남는다.
it('records a successful fetch while redacting credentials', async () => {
  const response = { status: 204, headers: new Headers({ 'content-length': '12' }) };
  fetchOriginal.mockResolvedValue(response);
  const result = await fetch('https://user:pass@example.com/a?token=secret&other=ok', { method: 'POST' });
  expect(result).toBe(response);
  expect(records[0]).toMatchObject({ kind: 'net', type: 'fetch', method: 'POST', status: 204, size: 12, url: 'https://REDACTED:REDACTED@example.com/a?token=REDACTED&other=ok' });
});

// 잡는 결함: fetch 실패나 비정상 인자가 기록 코드 때문에 다른 결과가 된다.
it('preserves fetch rejection and passes unusual arguments to the original', async () => {
  const error = new Error('offline');
  const promise = Promise.reject(error);
  fetchOriginal.mockReturnValueOnce(promise);
  expect(fetch('/a')).toBe(promise);
  await expect(promise).rejects.toBe(error);
  expect(records[0]).toMatchObject({ kind: 'net', type: 'fetch', status: 0 });
  const invalid = Promise.reject(error);
  fetchOriginal.mockReturnValueOnce(invalid);
  expect((fetch as unknown as () => Promise<Response>)()).toBe(invalid);
  await expect(invalid).rejects.toBe(error);
});

// 잡는 결함: XHR 완료가 기록되지 않거나 기록 처리 예외가 원래 요청을 막는다.
it('records XHR and preserves open and send when instrumentation throws', () => {
  const xhr = new XMLHttpRequest();
  xhr.open('PUT', 'https://example.com/x?token=secret');
  xhr.send();
  xhr.dispatchEvent(new Event('loadend'));
  expect(records[0]).toMatchObject({ kind: 'net', type: 'xmlhttprequest', method: 'PUT', status: 201, size: 12, url: 'https://example.com/x?token=REDACTED' });
  const malformed = new XMLHttpRequest();
  const url = { toString() { throw new Error('url'); } };
  expect(() => malformed.open('GET', url as unknown as string)).not.toThrow();
  const broken = new XMLHttpRequest();
  broken.open('GET', '/x');
  broken.addEventListener = () => { throw new Error('listener'); };
  expect(() => broken.send()).not.toThrow();
});

// 잡는 결함: 자원 항목을 빠뜨리거나 fetch·XHR을 중복 기록한다.
it('records buffered resources without duplicating fetch and XHR', () => {
  expect(observed).toEqual({ type: 'resource', buffered: true });
  observerCallback({ getEntries: () => [
    { name: 'https://example.com/a.css', initiatorType: 'link', transferSize: 42 },
    { name: '/a', initiatorType: 'fetch', transferSize: 2 },
    { name: '/b', initiatorType: 'xmlhttprequest', transferSize: 3 },
  ] });
  expect(records).toEqual([expect.objectContaining({ kind: 'net', url: 'https://example.com/a.css', type: 'link', size: 42 })]);
});
