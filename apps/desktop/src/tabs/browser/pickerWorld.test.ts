import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { expect, it, vi } from 'vitest';

// 잡는 결함: 격리 공간의 짚기와 초점이 탐색에 의존하거나 선택 요소 번호를 빠뜨린다.
it('sends picks and one focus per focus period through the world handler', () => {
  const bundle = readFileSync(resolve(process.cwd(), '../../packages/ui/dist/picker.js'), 'utf8');
  const postMessage = vi.fn();
  const host = window as unknown as { __AB_WORLD__: number; __ab: { refOf: (el: Element) => string }; webkit: unknown; __abHost: (msg: object) => void };
  host.__AB_WORLD__ = 1;
  host.__ab = { refOf: () => 'ref_9' };
  host.webkit = { messageHandlers: { agentbridge: { postMessage } } };
  Object.defineProperty(document, 'readyState', { configurable: true, value: 'loading' });
  const add = window.addEventListener.bind(window);
  window.addEventListener = ((type: string, listener: EventListener, options?: boolean | AddEventListenerOptions) =>
    add(type, (event: Event) => listener(new Proxy(event, { get(target, key) {
      if (key === 'isTrusted') return true;
      const value = Reflect.get(target, key);
      return typeof value === 'function' ? value.bind(target) : value;
    } })), options)) as typeof window.addEventListener;
  window.eval(bundle);
  window.addEventListener = add as typeof window.addEventListener;
  host.__abHost({ ab: 'mode', mode: 'agent' });
  const button = document.createElement('button');
  button.textContent = '대상';
  document.body.append(button);
  const url = location.href;
  button.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
  expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ ab: 'pick', ref: 'ref_9' }));
  window.dispatchEvent(new Event('pointerdown'));
  expect(postMessage.mock.calls.filter(([msg]) => msg.ab === 'focus')).toHaveLength(0);
  Object.defineProperty(document, 'readyState', { configurable: true, value: 'complete' });
  window.dispatchEvent(new Event('pointerdown'));
  window.dispatchEvent(new Event('focus'));
  expect(postMessage.mock.calls.filter(([msg]) => msg.ab === 'focus')).toHaveLength(1);
  window.dispatchEvent(new Event('blur'));
  window.dispatchEvent(new Event('focus'));
  expect(postMessage.mock.calls.filter(([msg]) => msg.ab === 'focus')).toHaveLength(2);
  expect(location.href).toBe(url);
});
