// 새 창의 빈 문서를 메인 창의 문서처럼 꾸민다: 스타일, html의 설정 값(언어 · 글꼴 · 배율 · 투명도), Solid의 이벤트 위임.
// 메인 문서에서 바뀌는 것도 따라간다.
import { DelegatedEvents, delegateEvents } from 'solid-js/web';
import type { AppWindow } from '../ui/windows';

type Sheet = HTMLStyleElement | HTMLLinkElement;
const isSheet = (n: Node): n is Sheet => n.nodeName === 'STYLE' || (n.nodeName === 'LINK' && (n as HTMLLinkElement).rel === 'stylesheet');

/** 메인 문서의 style 요소 → 새 창들에 둔 사본. */
const copies = new Map<Node, Set<HTMLStyleElement>>();

let mirroring = false;
/** 스크립트가 규칙을 직접 넣는 style 요소(편집기의 장식)는 글이 바뀌지 않아 MutationObserver가 모른다. 사본에도 같은 규칙을 넣는다. */
function mirrorRules(): void {
  if (mirroring) return;
  mirroring = true;
  const proto = CSSStyleSheet.prototype;
  const { insertRule, deleteRule } = proto;
  const each = (sheet: CSSStyleSheet, fn: (s: CSSStyleSheet) => void) => {
    for (const copy of (sheet.ownerNode && copies.get(sheet.ownerNode)) ?? []) if (copy.sheet) fn(copy.sheet);
  };
  proto.insertRule = function (rule, index) {
    const at = insertRule.call(this, rule, index);
    each(this, (s) => s.insertRule(rule, Math.min(at, s.cssRules.length)));
    return at;
  };
  proto.deleteRule = function (index) {
    deleteRule.call(this, index);
    each(this, (s) => index < s.cssRules.length && s.deleteRule(index));
  };
}

/** 메인 문서의 스타일을 새 문서에 두고 따라간다. */
function followStyles(doc: Document): () => void {
  mirrorRules();
  const mine = new Map<Node, Sheet>();
  const add = (n: Node) => {
    if (!isSheet(n) || mine.has(n)) return;
    const copy = doc.importNode(n, true);
    // 메인 문서의 순서를 지킨다(뒤에 온 규칙이 이긴다).
    let next = n.nextSibling;
    while (next && !mine.has(next)) next = next.nextSibling;
    doc.head.insertBefore(copy, next ? mine.get(next)! : null);
    mine.set(n, copy);
    if (n.nodeName !== 'STYLE') return;
    if (!copies.has(n)) copies.set(n, new Set());
    copies.get(n)!.add(copy as HTMLStyleElement);
    if (!n.textContent) for (const rule of n.sheet?.cssRules ?? []) copy.sheet?.insertRule(rule.cssText, copy.sheet.cssRules.length);
  };
  const drop = (n: Node) => {
    const copy = mine.get(n);
    if (!copy) return;
    copy.remove();
    mine.delete(n);
    const set = copies.get(n);
    set?.delete(copy as HTMLStyleElement);
    if (set?.size === 0) copies.delete(n);
  };
  document.head.childNodes.forEach(add);
  const observer = new MutationObserver((records) => {
    for (const r of records) {
      if (r.target === document.head) {
        r.removedNodes.forEach(drop);
        r.addedNodes.forEach(add);
        continue;
      }
      // style 요소의 글이 바뀌었다(편집기 테마, 개발 중 고친 스타일).
      const style = r.target.nodeName === 'STYLE' ? r.target : r.target.parentNode;
      const copy = style && mine.get(style);
      if (copy) copy.textContent = style.textContent;
    }
  });
  observer.observe(document.head, { childList: true, subtree: true, characterData: true });
  return () => {
    observer.disconnect();
    for (const n of [...mine.keys()]) drop(n);
  };
}

/** html의 값을 따라간다. `--layer-win`은 창마다 다른 구멍이라 옮기지 않는다(tabs/browser/layer.ts). */
function followRoot(doc: Document): () => void {
  const from = document.documentElement;
  const to = doc.documentElement;
  const sync = () => {
    to.lang = from.lang;
    const { browserHoles: _browserHoles, ...shared } = from.dataset;
    Object.assign(to.dataset, shared);
    for (const name of from.style) if (name !== '--layer-win') to.style.setProperty(name, from.style.getPropertyValue(name));
  };
  sync();
  const observer = new MutationObserver(sync);
  observer.observe(from, { attributes: true });
  return () => observer.disconnect();
}

/**
 * 새 창에 예약한 일이 창과 함께 사라지지 않게 한다. xterm과 Monaco는 예약한 갱신이 올 때까지 다음 갱신을 예약하지 않으므로, 하나라도
 * 사라지면 메인 창으로 돌아온 탭이 다시 그려지지 않는다. 타이머는 메인 창의 것을 쓰고, 오지 않은 화면 갱신은 닫힐 때 메인 창으로 넘긴다.
 */
function keepScheduled(w: AppWindow): () => void {
  for (const name of ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval'] as const) w[name] = window[name].bind(window) as never;
  const request = w.requestAnimationFrame.bind(w);
  const cancel = w.cancelAnimationFrame.bind(w);
  const waiting = new Map<number, FrameRequestCallback>();
  w.requestAnimationFrame = (fn) => {
    const id = request((now) => {
      waiting.delete(id);
      fn(now);
    });
    waiting.set(id, fn);
    return id;
  };
  w.cancelAnimationFrame = (id) => {
    waiting.delete(id);
    cancel(id);
  };
  return () => {
    for (const fn of waiting.values()) requestAnimationFrame(fn);
    waiting.clear();
    // 탭이 새 자리로 바꿔 걸기 전에 예약하는 것도 메인 창으로 보낸다.
    w.requestAnimationFrame = requestAnimationFrame.bind(window);
    w.cancelAnimationFrame = cancelAnimationFrame.bind(window);
  };
}

/** 새 문서를 꾸미고 화면을 그릴 요소를 돌려준다. `styled`는 파일로 된 스타일(배포본)을 다 불러왔을 때 끝난다. */
export function prepareDocument(w: AppWindow): { root: HTMLElement; styled: Promise<unknown>; dispose: () => void } {
  const doc = w.document;
  const offs = [followStyles(doc), followRoot(doc), keepScheduled(w)];
  delegateEvents([...DelegatedEvents], doc);
  const root = doc.createElement('div');
  root.id = 'root';
  doc.body.replaceChildren(root);
  const loaded = [...doc.head.querySelectorAll('link')].map((link) => new Promise((done) => (link.onload = link.onerror = done)));
  return { root, styled: Promise.all(loaded), dispose: () => offs.forEach((off) => off()) };
}
