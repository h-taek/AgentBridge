// 느린 두 묶음의 요청 규칙(계획 D4.3: 입력은 디바운스, 늦게 온 답은 버림, 요청 실패는 그 묶음만 비움).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Row } from './model';
import { createSearcher, type AsyncGroups } from './searcher';

const row = (key: string) => ({ key }) as Row;

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((a, b) => ((resolve = a), (reject = b)));
  return { promise, resolve, reject };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

function setup() {
  const convs: Record<string, ReturnType<typeof deferred<Row[]>>> = {};
  const files: Record<string, ReturnType<typeof deferred<Row[]>>> = {};
  const seen: AsyncGroups[] = [];
  const calls: string[] = [];
  const searcher = createSearcher({
    debounceMs: 100,
    onChange: (g) => seen.push(g),
    conversations: (text) => {
      calls.push(`c:${text}`);
      return (convs[text] = deferred<Row[]>()).promise;
    },
    files: (text) => {
      calls.push(`f:${text}`);
      return (files[text] = deferred<Row[]>()).promise;
    },
  });
  return { searcher, convs, files, seen, calls };
}

describe('createSearcher', () => {
  // 잡는 결함: 글자마다 요청을 보내거나, 앞 글자의 늦은 답이 지금 글자의 결과를 덮는다.
  it('sends only the last text after the pause and drops answers of an older text', async () => {
    const { searcher, convs, files, seen, calls } = setup();
    searcher.query('p');
    searcher.query('pt');
    await vi.advanceTimersByTimeAsync(100);
    expect(calls).toEqual(['c:pt', 'f:pt']);

    searcher.query('pty');
    await vi.advanceTimersByTimeAsync(100);
    convs['pty'].resolve([row('new')]);
    files['pty'].resolve([]);
    await vi.advanceTimersByTimeAsync(0);
    convs['pt'].resolve([row('old')]);
    await vi.advanceTimersByTimeAsync(0);
    expect(seen.at(-1)!.conversations.map((r) => r.key)).toEqual(['new']);
  });

  // 잡는 결함: 글이 바뀐 뒤 새 답이 오기 전에 앞 글의 결과가 남아 보이고, 한 묶음의 요청 실패가 다른 묶음의 결과를 지운다.
  it('clears both groups when the text changes and keeps the answer of a group whose sibling failed', async () => {
    const { searcher, convs, files, seen } = setup();
    searcher.query('pt');
    await vi.advanceTimersByTimeAsync(100);
    convs['pt'].resolve([row('c-old')]);
    files['pt'].resolve([row('f-old')]);
    await vi.advanceTimersByTimeAsync(0);
    expect(seen.at(-1)).toEqual({ conversations: [row('c-old')], files: [row('f-old')] });

    searcher.query('pty');
    expect(seen.at(-1)).toEqual({ conversations: [], files: [] });
    await vi.advanceTimersByTimeAsync(100);
    files['pty'].resolve([row('f1')]);
    convs['pty'].reject(new Error('core down'));
    await vi.advanceTimersByTimeAsync(0);
    expect(seen.at(-1)).toEqual({ conversations: [], files: [row('f1')] });
  });

  // 잡는 결함: 글을 지우거나 창을 닫은 뒤 늦게 온 답이 되살아나 빈 입력 칸 아래에 결과가 뜬다.
  it('clears and ignores late answers once the text is emptied', async () => {
    const { searcher, convs, files, seen } = setup();
    searcher.query('pty');
    await vi.advanceTimersByTimeAsync(100);
    convs['pty'].resolve([row('c1')]);
    files['pty'].resolve([row('f1')]);
    await vi.advanceTimersByTimeAsync(0);
    searcher.query('pt');
    await vi.advanceTimersByTimeAsync(100);
    searcher.dispose();
    expect(seen.at(-1)).toEqual({ conversations: [], files: [] });
    const n = seen.length;
    convs['pt'].resolve([row('late')]);
    await vi.advanceTimersByTimeAsync(0);
    expect(seen).toHaveLength(n);
  });

  // 잡는 결함: 글을 지우거나 창을 닫아도 백엔드의 파일 찾기가 끝까지 걷는다(큰 저장소에서 CPU·디스크를 계속 쓴다).
  it('cancels the running file search when the text is cleared or the window closes, only while one is running', async () => {
    const cancelled: string[] = [];
    const files: ReturnType<typeof deferred<Row[]>>[] = [];
    const searcher = createSearcher({
      debounceMs: 100,
      onChange: () => undefined,
      conversations: async () => [],
      files: () => (files[files.length] = deferred<Row[]>()).promise,
      cancelFiles: () => void cancelled.push('cancel'),
    });
    searcher.query('');
    expect(cancelled).toEqual([]); // 요청이 없었다
    searcher.query('pty');
    await vi.advanceTimersByTimeAsync(100);
    searcher.query(''); // 지움
    expect(cancelled).toEqual(['cancel']);
    files[0].resolve([]);
    await vi.advanceTimersByTimeAsync(0);
    searcher.query('');
    expect(cancelled).toEqual(['cancel']); // 끝난 요청은 다시 멈추지 않는다
    searcher.query('abc');
    await vi.advanceTimersByTimeAsync(100);
    searcher.dispose(); // 창 닫기
    expect(cancelled).toEqual(['cancel', 'cancel']);
  });
});
