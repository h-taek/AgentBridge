/** 웹뷰가 준비되지 않았거나 닫혔을 때 명령 처리기가 변환할 오류 코드. */
const NOT_READY = 'PAGE_NOT_READY';
type Waiter = { resolve: () => void; reject: (error: Error) => void };
const states = new Map<string, 'open' | 'gone' | 'replacing'>();
const waiters = new Map<string, Set<Waiter>>();

export function markOpened(tabId: string): void {
  states.set(tabId, 'open');
  const pending = waiters.get(tabId);
  waiters.delete(tabId);
  pending?.forEach((w) => w.resolve());
}

export function markGone(tabId: string): void {
  // 탭 종류를 바꾸며 닫는 이전 웹뷰다. 새 웹뷰를 기다리는 명령은 계속 기다린다.
  if (states.get(tabId) === 'replacing') {
    states.delete(tabId);
    return;
  }
  states.set(tabId, 'gone');
  const pending = waiters.get(tabId);
  waiters.delete(tabId);
  pending?.forEach((w) => w.reject(new Error(NOT_READY)));
}

/** 열린 웹뷰를 같은 탭의 다른 종류로 교체한다. */
export function markReplacing(tabId: string): void {
  states.set(tabId, 'replacing');
}

export const isOpened = (tabId: string): boolean => states.get(tabId) === 'open';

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
