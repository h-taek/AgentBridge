// 짚기 스크립트 번들(`packages/ui/dist/picker.js`)을 jsdom에서 실제로 돌린다. core 뷰어가 워크스페이스 HTML에 넣는 것과 같은 파일이다.
// 먼저 `pnpm --filter @agentbridge/ui build`가 있어야 한다(ui 시험도 같은 전제다).
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { afterEach, beforeAll, beforeEach, describe, expect, it } from 'vitest';

// 시험은 apps/desktop에서 돈다(vitest 루트).
const bundle = readFileSync(resolve(process.cwd(), '../../packages/ui/dist/picker.js'), 'utf8');
const origin = window.location.origin;

let messages: Array<Record<string, unknown>> = [];
const onMessage = (e: MessageEvent) => {
  const d = e.data as { ab?: string } | null;
  if (d && typeof d.ab === 'string' && d.ab !== 'mode') messages.push(d as Record<string, unknown>);
};

const tick = () => new Promise((r) => setTimeout(r, 10));

function install() {
  const script = document.createElement('script');
  script.setAttribute('data-ab-origin', origin);
  script.textContent = bundle;
  document.body.append(script);
}

/** 부모 창이 보낸 메시지. jsdom은 postMessage에 origin·source를 채우지 않아 이벤트에 직접 준다. */
function fromParent(data: unknown) {
  // 스크립트가 보는 `parent`와 같은 객체를 줘야 한다(시험 쪽 window.parent는 다른 객체다). 스크립트 쪽 창에서 꺼내 온다.
  const probe = document.createElement('script');
  probe.textContent = 'document.documentElement.__parent = parent;';
  document.body.append(probe);
  const ev = new MessageEvent('message', { data });
  Object.defineProperty(ev, 'origin', { value: origin });
  Object.defineProperty(ev, 'source', { value: (document.documentElement as unknown as { __parent: Window }).__parent });
  window.dispatchEvent(ev);
}

// 스크립트는 창에 리스너를 달아 떼지 못한다. 파일에서 한 번만 넣고 시험마다 문서 내용과 모드만 바꾼다.
beforeAll(() => install());
beforeEach(() => {
  messages = [];
  window.addEventListener('message', onMessage);
});
afterEach(() => window.removeEventListener('message', onMessage));

describe('picker bundle', () => {
  // 잡는 결함: 큰 요소의 텍스트가 통째로 앱에 가서 선택 메시지가 64KiB를 넘는다. 보낼 글은 200자에서 자르므로 자른 줄을 알 수 있게 201자까지만 보낸다.
  it('sends at most one char over the prompt text limit', async () => {
    document.body.insertAdjacentHTML('beforeend', `<p id="big" data-ab-line="3">${'가'.repeat(5000)}</p>`);
    fromParent({ ab: 'mode', mode: 'agent' });
    await tick();
    document.getElementById('big')!.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
    await tick();
    const pick = messages.find((m) => m.ab === 'pick') as { el: { text: string; line: number } } | undefined;
    expect(pick?.el.text).toHaveLength(201);
    expect(pick?.el.line).toBe(3);
    fromParent({ ab: 'mode', mode: 'read' });
  });

  // 잡는 결함: 링크·양식이 이 뷰어 서버 밖으로 가는데 막지 않는다(spec/02 5.4절). 같은 출처 링크는 막으면 안 된다. 읽기 모드에서도 막는다.
  it('blocks links and forms that leave the server origin and lets same-origin links through', async () => {
    document.body.insertAdjacentHTML('beforeend', `<a id="out" href="http://127.0.0.1:9999/x">out</a><a id="in" href="#next">in</a><form id="f" action="https://example.com/post"></form>`);
    const click = (id: string) => {
      const ev = new MouseEvent('click', { bubbles: true, cancelable: true });
      document.getElementById(id)!.dispatchEvent(ev);
      return ev.defaultPrevented;
    };
    expect(click('out')).toBe(true);
    expect(click('in')).toBe(false);
    document.getElementById('f')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    await tick();
    expect(messages.filter((m) => m.ab === 'blocked').map((m) => m.url)).toEqual(['http://127.0.0.1:9999/x', 'https://example.com/post']);
  });
});
