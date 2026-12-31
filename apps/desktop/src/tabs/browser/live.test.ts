import { describe, expect, it } from 'vitest';
import { markGone, markOpened, markReplacing, whenOpened } from './live';

describe('웹뷰 준비 대기', () => {
  it('waits for the replacement webview after the old one closes', async () => {
    markOpened('replace');
    markReplacing('replace');
    const pending = whenOpened('replace', 1000);
    markGone('replace');
    markOpened('replace');
    await expect(pending).resolves.toBeUndefined();
    markGone('replace');
  });
  // 잡는 결함: 이미 열린 웹뷰에 대한 명령이 불필요하게 기다린다.
  it('returns immediately for an open webview', async () => {
    markOpened('ready');
    await expect(whenOpened('ready', 100)).resolves.toBeUndefined();
    markGone('ready');
  });

  // 잡는 결함: 웹뷰 생성 중 도착한 명령이 생성 전에 실행된다.
  it('waits until the webview opens', async () => {
    let done = false;
    const pending = whenOpened('opening', 1000).then(() => { done = true; });
    await Promise.resolve();
    expect(done).toBe(false);
    markOpened('opening');
    await pending;
    expect(done).toBe(true);
    markGone('opening');
  });

  // 잡는 결함: 열리지 않는 웹뷰를 기다리는 명령이 끝없이 멈춘다.
  it('rejects on timeout', async () => {
    await expect(whenOpened('timeout', 1)).rejects.toThrow('PAGE_NOT_READY');
  });

  // 잡는 결함: 웹뷰가 죽거나 닫혀도 기다리는 명령이 계속 멈춘다.
  it('rejects pending and subsequent requests when gone', async () => {
    const pending = whenOpened('gone', 1000);
    markGone('gone');
    await expect(pending).rejects.toThrow('PAGE_NOT_READY');
    await expect(whenOpened('gone', 1000)).rejects.toThrow('PAGE_NOT_READY');
    markOpened('gone');
    await expect(whenOpened('gone', 1000)).resolves.toBeUndefined();
    markGone('gone');
  });
});
