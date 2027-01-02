// 짚기 스크립트 번들(`packages/ui/dist/picker.js`)을 jsdom에서 실제로 돌린다. core 뷰어가 워크스페이스 HTML에 넣는 것과 같은 파일이다.
// 먼저 `pnpm --filter @ergane/ui build`가 있어야 한다(ui 시험도 같은 전제다).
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

/**
 * 사용자의 입력을 흉내 낸다. jsdom은 `new Event`로 만든 이벤트의 `isTrusted`를 항상 false로 두고 바꿀 수 없다. 그래서 스크립트가 창에 다는
 * 리스너를 감싸, `userInput`이 켜진 동안 받는 이벤트를 `isTrusted`가 true인 것으로 보이게 한다(브라우저가 실제 입력에 하는 일).
 * 페이지 스크립트가 만든 합성 이벤트는 켜지 않은 채로 보내므로 false 그대로다.
 */
let userInput = false;
const asTrusted = (e: Event): Event =>
  new Proxy(e, {
    get(target, key) {
      if (key === 'isTrusted') return true;
      const value = Reflect.get(target, key) as unknown;
      return typeof value === 'function' ? (value as (...a: unknown[]) => unknown).bind(target) : value;
    },
  });

function user<T>(fn: () => T): T {
  userInput = true;
  try {
    return fn();
  } finally {
    userInput = false;
  }
}

/** 보이는 테두리들의 왼쪽 자리. 스크립트가 닫힌 섀도 안에 만들어서 만들 때 붙잡아 둔다. */
let shadow: ShadowRoot;
const outlines = () =>
  [...shadow.querySelectorAll('div')].filter((b) => b.style.display !== 'none').map((b) => b.style.left).sort();

const click = (id: string, real = true) => {
  const ev = new MouseEvent('click', { bubbles: true, cancelable: true });
  const target = document.getElementById(id)!;
  if (real) user(() => target.dispatchEvent(ev));
  else target.dispatchEvent(ev);
  return ev.defaultPrevented;
};

const press = (key: string, real: boolean) => {
  const ev = new KeyboardEvent('keydown', { key, bubbles: true });
  if (real) user(() => document.body.dispatchEvent(ev));
  else document.body.dispatchEvent(ev);
};

// 스크립트는 창에 리스너를 달아 떼지 못한다. 파일에서 한 번만 넣고 시험마다 문서 내용과 모드만 바꾼다.
beforeAll(() => {
  // Navigation API가 있는 웹뷰를 흉내 낸다(jsdom에는 없다). 스크립트는 설치할 때 이 객체에 `navigate` 처리기를 단다.
  const nav = document.createElement('script');
  nav.textContent = 'window.navigation = new EventTarget(); document.documentElement.__nav = window.navigation;';
  document.body.append(nav);
  const add = window.addEventListener.bind(window);
  window.addEventListener = ((type: string, listener: EventListener, options?: boolean | AddEventListenerOptions) =>
    add(type, (e: Event) => listener(userInput ? asTrusted(e) : e), options)) as typeof window.addEventListener;
  const attach = Element.prototype.attachShadow;
  Element.prototype.attachShadow = function (init) {
    shadow = attach.call(this, init);
    return shadow;
  };
  try {
    install();
  } finally {
    Element.prototype.attachShadow = attach;
    window.addEventListener = add as typeof window.addEventListener;
  }
});
beforeEach(() => {
  messages = [];
  window.addEventListener('message', onMessage);
});
afterEach(() => {
  window.removeEventListener('message', onMessage);
  fromParent({ ab: 'mode', mode: 'read' }); // 시험이 중간에 실패해도 다음 시험이 에이전트 모드를 물려받지 않게
  fromParent({ ab: 'nav', external: 'block' });
});

describe('picker bundle', () => {
  // 잡는 결함: 1440px 페이지를 좁은 탭에 줄여 보이면 테두리가 1px보다 가늘어져 보이지 않는다.
  it('keeps the outline the same thickness on screen when the page is shown smaller', async () => {
    document.body.insertAdjacentHTML('beforeend', '<p id="thin">대상</p>');
    fromParent({ ab: 'mode', mode: 'agent' });
    fromParent({ ab: 'scale', scale: 0.25 });
    await tick();
    click('thin');
    await tick();
    const shown = [...shadow.querySelectorAll('div')].filter((b) => b.style.display !== 'none');
    expect(shown.map((b) => b.style.borderWidth)).toContain('8px');
    fromParent({ ab: 'scale', scale: 1 });
  });

  // 잡는 결함: 큰 요소의 텍스트가 통째로 앱에 가서 선택 메시지가 64KiB를 넘는다. 보낼 글은 200자에서 자르므로 자른 줄을 알 수 있게 201자까지만 보낸다.
  it('sends at most one char over the prompt text limit', async () => {
    document.body.insertAdjacentHTML('beforeend', `<p id="big" data-ab-line="3">${'가'.repeat(5000)}</p>`);
    fromParent({ ab: 'mode', mode: 'agent' });
    await tick();
    click('big');
    await tick();
    const pick = messages.find((m) => m.ab === 'pick') as { el: { text: string; line: number } } | undefined;
    expect(pick?.el.text).toHaveLength(201);
    expect(pick?.el.line).toBe(3);
  });

  // 잡는 결함: 페이지 스크립트가 `click()`·`dispatchEvent`로 합성 클릭·Escape를 만들어 사용자 모르게 선택·전송을 일으킨다. 선택은 사용자의 입력으로만 일어난다.
  it('ignores synthetic clicks and Escape but handles real ones', async () => {
    document.body.insertAdjacentHTML('beforeend', '<p id="t1">대상</p>');
    fromParent({ ab: 'mode', mode: 'agent' });
    await tick();
    click('t1', false);
    press('Escape', false);
    await tick();
    expect(messages.filter((m) => m.ab === 'pick' || m.ab === 'escape')).toEqual([]);

    press('Escape', true);
    click('t1');
    await tick();
    expect(messages.map((m) => m.ab)).toEqual(expect.arrayContaining(['pick', 'escape']));
  });

  // 잡는 결함: 요소를 짚은 뒤 마우스를 옮기면 짚은 요소의 테두리가 사라지거나, 마우스가 올라간 요소에 테두리가 안 뜬다. 패널을 닫아도 짚은
  // 요소에 테두리가 남는다.
  it('outlines the picked element together with the hovered one until the pick is released', () => {
    document.body.insertAdjacentHTML('beforeend', '<p id="o1">가</p><p id="o2">나</p>');
    const at = (id: string, left: number) => {
      document.getElementById(id)!.getBoundingClientRect = () => new DOMRect(left, 0, 10, 10);
    };
    at('o1', 100);
    at('o2', 200);
    const over = (id: string) => document.getElementById(id)!.dispatchEvent(new Event('pointerover', { bubbles: true }));
    fromParent({ ab: 'mode', mode: 'agent' });
    over('o1');
    click('o1');
    over('o2');
    expect(outlines()).toEqual(['100px', '200px']);

    click('o2');
    expect(outlines()).toEqual(['200px', '200px']);

    fromParent({ ab: 'mode', mode: 'agent' });
    over('o1');
    expect(outlines()).toEqual(['100px']);
  });

  // 잡는 결함: 링크·양식이 이 뷰어 서버 밖으로 가는데 막지 않는다(spec/02 5.4절). 같은 출처 링크는 막으면 안 된다. 읽기 모드에서도 막는다.
  it('blocks links that leave the server origin and lets same-origin links through', async () => {
    document.body.insertAdjacentHTML('beforeend', '<a id="out" href="http://127.0.0.1:9999/x">out</a><a id="in" href="#next">in</a><a id="rel" href="/page2.html">rel</a>');
    expect(click('out')).toBe(true);
    expect(click('in')).toBe(false);
    expect(click('rel')).toBe(false);
    await tick();
    expect(messages.filter((m) => m.ab === 'blocked').map((m) => m.url)).toEqual(['http://127.0.0.1:9999/x']);
  });

  // 잡는 결함: 제출 단추의 `formaction`이나 `<input name=action>`으로 가린 `form.action`이 검사를 빠져나가 서버 밖으로 제출된다.
  it('checks the address a form submission really goes to', async () => {
    document.body.insertAdjacentHTML(
      'beforeend',
      `<form id="plain" action="/ok.html"><button id="plainBtn"></button></form>
       <form id="viaButton" action="/ok.html"><button id="b1" formaction="https://example.com/steal"></button></form>
       <form id="clobbered" action="https://example.com/post"><input name="action" value="/ok.html"></form>
       <form id="sameBtn" action="https://example.com/post"><button id="b2" formaction="/local.html"></button></form>
       <form id="emptyBtn" action="https://example.com/post"><button id="b3" formaction=""></button></form>
       <form id="emptyAction" action=""><button id="b4"></button></form>
       <form id="noAction"><button id="b5"></button></form>`,
    );
    const submit = (formId: string, submitterId?: string) => {
      const ev = new Event('submit', { bubbles: true, cancelable: true });
      if (submitterId) Object.defineProperty(ev, 'submitter', { value: document.getElementById(submitterId) });
      document.getElementById(formId)!.dispatchEvent(ev);
      return ev.defaultPrevented;
    };
    expect(submit('plain', 'plainBtn')).toBe(false);
    expect(submit('viaButton', 'b1')).toBe(true);
    expect(submit('clobbered')).toBe(true);
    expect(submit('sameBtn', 'b2')).toBe(false); // 단추의 formaction이 양식의 action을 대신한다
    // 빈 글은 브라우저 규칙대로 문서 주소다: 빈 formaction은 양식의 action으로 넘어가지 않고, 빈 action·없는 action은 같은 문서로 간다.
    expect(submit('emptyBtn', 'b3')).toBe(false);
    expect(submit('emptyAction', 'b4')).toBe(false);
    expect(submit('noAction', 'b5')).toBe(false);
    await tick();
    expect(messages.filter((m) => m.ab === 'blocked').map((m) => m.url)).toEqual(['https://example.com/steal', 'https://example.com/post']);
  });

  // 잡는 결함: 브라우저 탭(따라가기 모드)에서 서버 밖으로 가는 링크·GET 양식이 막히거나 `blocked`로 알려 탭이 그 주소를 열지 못한다.
  // 따라가기를 켜지 않은 뷰어(익스텐션)는 계속 `blocked`다. GET 양식은 입력값이 주소에 실려야 같은 곳으로 간다.
  it('reports leaving links and GET forms as external in follow mode', async () => {
    document.body.insertAdjacentHTML(
      'beforeend',
      '<a id="f-out" href="https://example.com/a">out</a><form id="f-form" action="https://example.com/search" method="get"><input name="q" value="한 글"></form>',
    );
    fromParent({ ab: 'nav', external: 'follow' });
    expect(click('f-out')).toBe(true);
    const form = document.getElementById('f-form')!;
    const submit = new Event('submit', { bubbles: true, cancelable: true });
    form.dispatchEvent(submit);
    expect(submit.defaultPrevented).toBe(true);
    await tick();
    expect(messages.filter((m) => m.ab === 'external').map((m) => m.url)).toEqual([
      'https://example.com/a',
      'https://example.com/search?q=%ED%95%9C+%EA%B8%80',
    ]);
    expect(messages.filter((m) => m.ab === 'blocked')).toEqual([]);
  });

  // 잡는 결함: 스크립트가 `location = …`으로 서버 밖으로 가는 것을 못 알아채 아무 일도 없이 막히거나(따라가기) 막지 않은 채 알리지 않는다.
  // 따라가기를 켜지 않은 뷰어에서는 이 길을 건드리지 않는다.
  it('catches script navigations away from the server only in follow mode', async () => {
    const navigate = (url: string) => {
      const ev = Object.assign(new Event('navigate', { cancelable: true }), { destination: { url } });
      (document.documentElement as unknown as { __nav: EventTarget }).__nav.dispatchEvent(ev);
      return ev.defaultPrevented;
    };
    expect(navigate('https://example.com/x')).toBe(false);
    await tick();
    expect(messages).toEqual([]);

    fromParent({ ab: 'nav', external: 'follow' });
    expect(navigate(`${origin}/same.html`)).toBe(false);
    expect(navigate('https://example.com/x')).toBe(true);
    await tick();
    expect(messages.filter((m) => m.ab === 'external').map((m) => m.url)).toEqual(['https://example.com/x']);
  });
});
