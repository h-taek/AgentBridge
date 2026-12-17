// 문서 안 링크 누르기: 메인 웹뷰는 이동하지 않고 웹·메일 주소만 시스템 브라우저로 간다.
import { beforeEach, describe, expect, it, vi } from 'vitest';

const m = vi.hoisted(() => ({ call: vi.fn(async () => undefined) }));
vi.mock('../invoke', () => ({ call: m.call }));

const { openLinkInSystemBrowser } = await import('./external');

function click(html: string, selector: string): MouseEvent {
  const host = document.createElement('div');
  host.innerHTML = html;
  host.addEventListener('click', openLinkInSystemBrowser);
  document.body.append(host);
  const ev = new MouseEvent('click', { bubbles: true, cancelable: true });
  host.querySelector(selector)!.dispatchEvent(ev);
  host.remove();
  return ev;
}

beforeEach(() => m.call.mockClear());

describe('links in documents', () => {
  // 잡는 결함: 링크를 누르면 메인 웹뷰가 그 페이지로 이동해 작업 화면이 사라진다(이동을 막지 않는다). 링크 안의 글자를 눌러도 같다.
  it('never lets the main webview follow a link, and opens web and mail links in the system browser', () => {
    for (const [href, selector] of [
      ['https://example.com/a?b=1', 'a'],
      ['mailto:a@b.c', 'a'],
      ['https://example.com/', 'em'],
    ] as const) {
      m.call.mockClear();
      const ev = click(`<a href="${href}"><em>x</em></a>`, selector);
      expect(ev.defaultPrevented, href).toBe(true);
      expect(m.call).toHaveBeenCalledWith('browser_open_external', { url: href });
    }
  });

  // 잡는 결함: 웹이 아닌 링크(`file:`·앱 문서 안 앵커·상대 경로·`javascript:`)가 시스템에 넘어가 로컬 파일이나 다른 앱이 열린다.
  it('opens nothing for other links but still blocks navigation', () => {
    for (const href of ['file:///etc/hosts', '#section', 'docs/a.md', 'javascript:alert(1)', 'tauri://localhost/']) {
      const ev = click(`<a href="${href}">x</a>`, 'a');
      expect(ev.defaultPrevented, href).toBe(true);
    }
    expect(m.call).not.toHaveBeenCalled();
  });
});
