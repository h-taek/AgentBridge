import { VIEWER_TEXT_MAX } from '../payload/index';
import { keyOf, pickUrl, type TopMsg } from './sign';

// 서명하기 전 메시지가 지나가는 자리에서 페이지가 바꿀 수 있는 것(배열 메서드·이터레이터·프로토타입의 인덱스 접근자·`setTimeout`)을 쓰지 않도록
// 시작할 때 원본을 잡고, 큐는 프로토타입 없는 객체에 정수 키로 둔다. 페이지가 큐에 메시지를 끼워 넣으면 그것이 앱의 서명을 받게 된다.
const create = Object.create;
const setT = window.setTimeout;

// 서빙되는 페이지 안에서 도는 유일한 우리 코드다. 페이지는 신뢰 대상이 아니므로 이 스크립트는
// 사용자가 치는 글을 보지 않는다 — 좌표와 요소 정보만 밖으로 보낸다(spec 3.4).
(() => {
  // 두 가지로 쓴다. (1) core 뷰어가 워크스페이스 HTML 끝에 `<script data-ab-origin>`으로 넣는다: iframe 안에서 돌고 부모
  // 창에 postMessage로 말한다. (2) 데스크톱 앱이 브라우저 탭의 일반 웹 페이지에 초기화 스크립트로 넣는다: `window.__AB_TOP__`을
  // 1로 둔 뒤 이 번들을 이어 붙이고, 페이지는 최상위 창이라 부모가 없다. 이때는 `abpick://p?d=<JSON>` 이동을 시도해 앱에 알리고
  // (앱이 이동을 취소한다), 앱이 `window.__abHost(메시지)`로 말한다(계획 4.4절).
  const origin = document.currentScript?.getAttribute('data-ab-origin') ?? '';
  const world = (window as { __AB_WORLD__?: unknown }).__AB_WORLD__ === 1 && window === window.top;
  const topLevel = world || ((window as { __AB_TOP__?: unknown }).__AB_TOP__ === 1 && window === window.top);
  if (!origin && !topLevel) return;

  // 문서 시작에는 documentElement가 없을 수 있어(초기화 스크립트) 오버레이는 처음 쓸 때 만든다. iframe 쪽은 지금처럼 바로 만든다.
  // 상자는 둘이다: 마우스가 올라간 요소와, 짚어서 패널이 열려 있는 요소.
  let boxes: { hover: HTMLDivElement; picked: HTMLDivElement } | null = null;
  const ensureBoxes = () => {
    if (boxes) return boxes;
    const host = document.createElement('div');
    host.style.cssText = 'position:fixed;inset:0;pointer-events:none;z-index:2147483647';
    const root = host.attachShadow({ mode: 'closed' });
    const make = () => {
      const box = document.createElement('div');
      box.style.cssText = 'position:fixed;border:2px solid #ff8c00;pointer-events:none;display:none';
      root.appendChild(box);
      return box;
    };
    boxes = { hover: make(), picked: make() };
    document.documentElement.appendChild(host);
    return boxes;
  };
  if (!topLevel) ensureBoxes();

  let agent = false;
  // shift+클릭 대신 보낸 클릭이 이 리스너를 다시 지나는 동안 켠다. 안 켜면 그 클릭을 짚는다.
  let passing = false;
  let picked: Element | null = null;
  let hover: Element | null = null;
  // 페이지가 화면에 보이는 배율. 앱이 페이지를 줄여 보이면 테두리도 줄어 보이지 않게 되므로 그만큼 굵게 그린다.
  let scale = 1;

  // 최상위 창: 이동 시도는 문서를 다 읽은 뒤에만 한다(읽는 도중에 하면 페이지 읽기가 멈춘다, research 13 5절). 연달아 시도하면
  // 앞 것이 묻힐 수 있어 30ms 간격으로 하나씩 보내고, 아직 안 보낸 rect는 최신 것 하나만 남긴다.
  type Out = { ab: string };
  // 앱이 모드를 켤 때(`eval`로만) 알려 주는 일회용 열쇠. 최상위 창 메시지마다 이 열쇠로 서명하고(주소에는 서명만 싣는다), 앱은 서명이 맞고 보이는
  // 탭의 짚기 모드일 때만 받는다(원격 페이지·그 안 프레임이 `abpick:` 이동으로 요소 선택을 위조하지 못하게). 열쇠는 이 클로저와 sign.ts의
  // 바이트 배열에만 있다 — 전역·DOM·이벤트 객체·페이지가 바꿀 수 있는 내장 함수에 넘기지 않는다.
  let key: Uint8Array | null = null;
  const queue = create(null) as Record<number, TopMsg>;
  let head = 0;
  let tail = 0;
  let outTimer = 0;
  let loading = false;
  const drain = () => {
    outTimer = 0;
    if (document.readyState !== 'complete') {
      if (!loading) {
        loading = true;
        addEventListener('load', () => {
          loading = false;
          drain();
        }, { once: true });
      }
      return;
    }
    if (head === tail) return;
    const msg = queue[head];
    delete queue[head];
    head += 1;
    if (key) location.href = pickUrl(key, msg);
    if (head < tail) outTimer = setT(drain, 30);
  };
  const sendTop = (msg: TopMsg) => {
    if (msg.ab === 'rect') {
      for (let i = head; i < tail; i += 1) {
        if (queue[i].ab !== 'rect') continue;
        for (let j = i; j < tail - 1; j += 1) queue[j] = queue[j + 1];
        delete queue[tail - 1];
        tail -= 1;
        break;
      }
    }
    queue[tail] = msg;
    tail += 1;
    if (!outTimer && !loading) drain();
  };
  const send = (msg: Out & Record<string, unknown>) => {
    if (world) (window as unknown as { webkit: { messageHandlers: { ergane: { postMessage: (message: unknown) => void } } } }).webkit.messageHandlers.ergane.postMessage(msg);
    else if (!topLevel) parent.postMessage(msg, origin);
    else if (msg.ab === 'pick' || msg.ab === 'rect' || msg.ab === 'escape') sendTop(msg as unknown as TopMsg);
  };

  // 오버레이는 position:fixed라 화면 기준으로 그린다. 페이지가 스크롤되면 요소는 움직이는데
  // 상자는 그 자리에 남으므로, 스크롤·크기 변화 때마다 다시 그려야 한다.
  const drawBox = (which: 'hover' | 'picked', el: Element | null) => {
    if (!el || !el.isConnected) {
      if (boxes) boxes[which].style.display = 'none';
      return;
    }
    const b = ensureBoxes()[which];
    const r = el.getBoundingClientRect();
    b.style.left = `${r.left}px`;
    b.style.top = `${r.top}px`;
    b.style.width = `${r.width}px`;
    b.style.height = `${r.height}px`;
    b.style.borderWidth = `${2 / scale}px`;
    b.style.display = 'block';
  };
  const draw = () => {
    drawBox('hover', hover);
    drawBox('picked', picked);
  };
  const rectOf = (el: Element) => {
    const r = el.getBoundingClientRect();
    return { x: r.left, y: r.top, w: r.width, h: r.height };
  };

  // 선택자는 id가 있으면 거기서 끊고, 없으면 nth-of-type으로 네 단계까지 올라간다.
  const selectorOf = (el: Element): string => {
    const parts: string[] = [];
    let cur: Element | null = el;
    while (cur && parts.length < 4) {
      if (cur.id) {
        parts.unshift(`#${cur.id}`);
        break;
      }
      let index = 1;
      let sibling = cur.previousElementSibling;
      while (sibling) {
        if (sibling.tagName === cur.tagName) {
          index += 1;
        }
        sibling = sibling.previousElementSibling;
      }
      parts.unshift(`${cur.tagName.toLowerCase()}:nth-of-type(${index})`);
      cur = cur.parentElement;
    }
    return parts.join(' > ');
  };

  // 태그명과 data-ab-line을 뺀 속성만 담는다.
  const tagOf = (el: Element): string => {
    const parts: string[] = [el.tagName.toLowerCase()];
    for (let i = 0; i < el.attributes.length; i += 1) {
      const attr = el.attributes[i];
      if (attr.name === 'data-ab-line') continue;
      parts.push(attr.value !== '' ? `${attr.name}="${attr.value}"` : attr.name);
    }
    return parts.join(' ');
  };

  const describe = (el: Element) => {
    const stamped = el.closest('[data-ab-line]');
    return {
      line: Number(stamped?.getAttribute('data-ab-line') ?? 0),
      lineIsAncestor: stamped !== el,
      selector: selectorOf(el),
      tag: tagOf(el),
      // 앱은 선택 메시지를 64KiB까지만 받는다. 보낼 글은 어차피 VIEWER_TEXT_MAX자에서 자르므로(payload) 그보다 하나 더 남겨 자른 것을 알 수 있게 한다.
      text: (el.textContent ?? '').trim().slice(0, VIEWER_TEXT_MAX + 1),
    };
  };

  // 서버 밖으로 가는 링크·양식·스크립트 이동을 막을지 따라갈지. 기본은 막기다(익스텐션 뷰어, spec/02 5.4절). 데스크톱 브라우저 탭은 브라우저라서
  // 호스트가 `{ab:'nav', external:'follow'}`로 따라가기로 바꾼다(spec/02 6.3절): 이동은 이 페이지에서 취소하고 주소를 호스트에 알린다.
  let followExternal = false;

  const onHost = (d: { ab?: string; mode?: string; y?: number; nonce?: unknown; external?: unknown; scale?: unknown } | null | undefined) => {
    if (d?.ab === 'nav') {
      followExternal = d.external === 'follow';
    } else if (d?.ab === 'mode') {
      if (d.mode !== 'agent' && d.mode !== 'read') return;
      agent = d.mode === 'agent';
      key = agent && typeof d.nonce === 'string' ? keyOf(d.nonce) : null;
      // 에이전트 모드를 다시 알리면 짚은 요소를 놓는다(익스텐션 뷰어가 모드를 켠 채 패널만 닫을 때).
      picked = null;
      if (!agent) hover = null;
      draw();
    } else if (d?.ab === 'scale') {
      if (typeof d.scale !== 'number' || !(d.scale > 0)) return;
      scale = d.scale;
      draw();
    } else if (d?.ab === 'reload') {
      location.reload();
    } else if (d?.ab === 'scroll') {
      if (typeof d.y !== 'number' || !isFinite(d.y)) return;
      const y = d.y;
      scrollTo(0, y);
      if (document.readyState !== 'complete') {
        addEventListener('load', () => scrollTo(0, y), { once: true });
      }
    }
  };
  if (topLevel) {
    // 앱이 `webview.eval`로 부른다. 목록에 드러나지 않게 한다.
    Object.defineProperty(window, '__abHost', { value: onHost, enumerable: false, configurable: false });
  } else {
    addEventListener('message', (e) => {
      if (e.origin !== origin) return; // 페이지가 자기에게 보낸 것은 출처가 달라 걸러진다
      if (e.source !== parent) return; // 부모(뷰어 웹뷰)가 보낸 것만 — 페이지 안의 다른 프레임이 흉내 내지 못하게
      onHost(e.data as { ab?: string; mode?: string; y?: number });
    });
  }

  addEventListener(
    'pointerover',
    (e) => {
      if (!agent) return;
      const el = e.target as Element | null;
      if (!el || !(el instanceof Element)) return;
      hover = el;
      draw();
    },
    true,
  );

  addEventListener(
    'click',
    (e) => {
      // 합성 클릭(페이지 스크립트가 `click()`·`dispatchEvent`로 만든 것)은 짚지 않는다 — 선택은 사용자의 입력으로만 일어난다.
      if (!agent || passing || !e.isTrusted) return;
      // shift+클릭은 짚지 않고 페이지의 일반 클릭으로 보낸다 — 메뉴를 열어야 보이는 요소를 짚으려면
      // 페이지를 조작할 수 있어야 한다(0.8.0 spec/01 §1). 그대로 흘리면 브라우저가 링크의
      // shift+클릭을 새 창 열기로 읽으므로, 원래 클릭은 막고 Shift를 뺀 클릭을 같은 요소에 다시 보낸다.
      if (e.shiftKey) {
        e.preventDefault();
        e.stopImmediatePropagation();
        passing = true;
        try {
          e.target?.dispatchEvent(
            new MouseEvent('click', {
              bubbles: true,
              cancelable: true,
              composed: true,
              view: window,
              detail: e.detail,
              screenX: e.screenX,
              screenY: e.screenY,
              clientX: e.clientX,
              clientY: e.clientY,
              button: e.button,
              buttons: e.buttons,
            }),
          );
        } finally {
          passing = false;
        }
        return;
      }
      e.preventDefault();
      e.stopPropagation();
      picked = e.target as Element;
      draw();
      const ref = world ? (globalThis as typeof globalThis & { __ab?: { refOf: (el: Element) => unknown } }).__ab?.refOf(picked) : undefined;
      send({ ab: 'pick', el: describe(picked), rect: rectOf(picked), ...(world ? { ref } : {}) });
    },
    true,
  );

  // 외부 출처로의 이동 막기(spec/02 5.4절). 링크·양식이 다른 출처의 http(s) 주소로 가려 하면 막고 앱에 알린다. 개발 실행의 앱 문서에는 CSP의
  // frame-src가 붙지 않고 묶음의 frame-src는 로컬 포트 전체를 허용하므로, 이 서버 밖으로 가는 길은 페이지 안에서도 막는다.
  if (!topLevel) {
    // 주소는 속성 글을 문서 기준 주소로 푼 것으로 본다. 프로퍼티(`a.href`·`form.action`)는 쓰지 않는다: `<input name=action>`이 `form.action`을
    // 가리고, SVG `<a>`의 `href`는 문자열이 아니다.
    // 빈 글은 브라우저 규칙대로 문서 주소다(`formaction=""`·`action=""`·속성 없음).
    const resolved = (raw: string | null): URL | null => {
      try {
        return raw === null || raw === '' ? new URL(location.href) : new URL(raw, document.baseURI);
      } catch {
        return null;
      }
    };
    const leaves = (u: URL | null): boolean => !!u && /^https?:$/.test(u.protocol) && u.origin !== location.origin;
    // 서버 밖으로 가려는 것을 알린다: 따라가기 모드면 `external`(호스트가 그 주소를 연다), 아니면 `blocked`(막았다는 알림).
    const leave = (href: string) => send({ ab: followExternal ? 'external' : 'blocked', url: href });
    addEventListener(
      'click',
      (e) => {
        // 에이전트 모드의 클릭은 위의 짚기 처리기가 맡는다. 거기서 Shift로 다시 보낸 클릭(passing)은 일반 클릭이라 여기서 막는다.
        if (agent && !passing) return;
        const a = (e.target as Element | null)?.closest?.('a[href], area[href]');
        const url = a ? resolved(a.getAttribute('href')) : null;
        if (url && leaves(url)) {
          e.preventDefault();
          e.stopImmediatePropagation();
          leave(url.href);
        }
      },
      true,
    );
    // 스크립트 이동(`location = …`)은 클릭·제출 처리기를 거치지 않는다. 따라가기 모드에서만 Navigation API로 알아채 같은 길로 보낸다
    // (없는 WebView에서는 호스트가 CSP 위반 신고로 대신 알아챈다).
    const navigation = (window as { navigation?: EventTarget }).navigation;
    navigation?.addEventListener('navigate', (e) => {
      if (!followExternal) return;
      const ev = e as Event & { destination?: { url?: string } };
      const url = resolved(ev.destination?.url ?? null);
      if (url && ev.destination?.url && leaves(url)) {
        if (ev.cancelable) ev.preventDefault();
        leave(url.href);
      }
    });
    // 제출은 실제로 가는 주소로 본다: 제출 단추의 `formaction`이 있으면 그것이, 없으면 양식의 `action`이 간다.
    addEventListener(
      'submit',
      (e) => {
        const form = e.target as HTMLFormElement | null;
        if (!form) return;
        const submitter = (e as SubmitEvent).submitter as HTMLElement | null;
        // 제출 단추에 `formaction` 속성이 있으면(빈 글이어도) 그것이 양식의 `action` 대신 쓰인다.
        const own = submitter?.getAttribute('formaction') ?? null;
        const url = resolved(own !== null ? own : form.getAttribute('action'));
        if (url && leaves(url)) {
          e.preventDefault();
          e.stopImmediatePropagation();
          // 따라갈 때 GET 양식은 입력값을 주소에 싣는다. POST 본문은 호스트가 다른 웹뷰로 보낼 수 없어 주소만 간다.
          const method = (submitter?.getAttribute('formmethod') ?? form.getAttribute('method') ?? 'get').toLowerCase();
          if (followExternal && method === 'get') {
            const query = new URLSearchParams();
            new FormData(form).forEach((v, k) => {
              if (typeof v === 'string') query.append(k, v);
            });
            url.search = query.toString();
          }
          leave(url.href);
        }
      },
      true,
    );
  }

  addEventListener(
    'keydown',
    (e) => {
      // 무엇을 닫을지는 밖이 정한다. 여기서는 키가 눌렸다는 것만 넘긴다.
      if (agent && e.isTrusted && e.key === 'Escape') send({ ab: 'escape' });
    },
    true,
  );

  const follow = () => {
    draw();
    if (picked) send({ ab: 'rect', rect: rectOf(picked) });
  };
  addEventListener('scroll', follow, true);
  addEventListener('resize', follow);
  // 이동 기록·스크롤 복원·준비 신호는 iframe 쪽(뷰어 이동 기록)만 쓴다. 일반 웹 페이지는 웹뷰의 자체 기록을 쓴다.
  if (!topLevel) {
    addEventListener('hashchange', () => send({ ab: 'hash', url: location.pathname + location.hash }));
    addEventListener('pagehide', () => send({ ab: 'leave', y: scrollY }));
    send({ ab: 'ready', url: location.pathname + location.hash });
  }
})();
