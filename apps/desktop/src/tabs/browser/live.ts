/** 웹뷰가 준비되지 않았거나 닫혔을 때 명령 처리기가 변환할 오류 코드. */
const NOT_READY = 'PAGE_NOT_READY';
type Waiter = { resolve: () => void; reject: (error: Error) => void };
const states = new Map<string, 'open' | 'gone'>();
const waiters = new Map<string, Set<Waiter>>();

export function markOpened(tabId: string): void {
  states.set(tabId, 'open');
  const pending = waiters.get(tabId);
  waiters.delete(tabId);
  pending?.forEach((w) => w.resolve());
}

export function markGone(tabId: string): void {
  states.set(tabId, 'gone');
  const pending = waiters.get(tabId);
  waiters.delete(tabId);
  pending?.forEach((w) => w.reject(new Error(NOT_READY)));
}

export function whenOpened(tabId: string, timeoutMs: number): Promise<void> {
  if (states.get(tabId) === 'open') return Promise.resolve();
  if (states.get(tabId) === 'gone') return Promise.reject(new Error(NOT_READY));
  return new Promise((resolve, reject) => {
    let pending = waiters.get(tabId);
    if (!pending) waiters.set(tabId, (pending = new Set()));
    const set = pending;
    const timer = setTimeout(() => {
      set.delete(waiter);
      if (set.size === 0) waiters.delete(tabId);
      reject(new Error(NOT_READY));
    }, timeoutMs);
    const waiter: Waiter = {
      resolve: () => { clearTimeout(timer); resolve(); },
      reject: (error) => { clearTimeout(timer); reject(error); },
    };
    set.add(waiter);
  });
}
