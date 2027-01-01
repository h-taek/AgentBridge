/** 문서마다 격리 공간에서 한 번 실행한다. 함수 자체가 주입할 스크립트다. */
export function installAgent(): void {
  const refs = new WeakMap<Element, string>();
  const elements = new Map<string, Element>();
  let next = 1;
  const refOf = (el: Element): string => {
    let ref = refs.get(el);
    if (!ref) {
      ref = `ref_${next++}`;
      refs.set(el, ref);
      elements.set(ref, el);
    }
    return ref;
  };
  const element = (ref: string): Element => {
    const el = elements.get(ref);
    if (!el || !el.isConnected || el.ownerDocument !== document) {
      throw new Error(`${ref} 요소가 없다. 페이지가 바뀌었거나 다른 탭의 번호다. browser read로 다시 읽는다.`);
    }
    return el;
  };
  const clean = (s: string | null | undefined): string => (s ?? '').replace(/\s+/g, ' ').trim();
  const role = (el: Element): string => {
    const explicit = el.getAttribute('role');
    if (explicit) return explicit.split(/\s+/)[0];
    const tag = el.localName;
    if (/^h[1-6]$/.test(tag)) return 'heading';
    if (tag === 'button') return 'button';
    if (tag === 'label') return 'label';
    if (tag === 'a' && el.hasAttribute('href')) return 'link';
    if (tag === 'img') return 'image';
    if (tag === 'select') return 'combobox';
    if (tag === 'textarea') return 'textbox';
    if (tag === 'input') {
      const type = (el as HTMLInputElement).type;
      if (type === 'checkbox' || type === 'radio') return type;
      if (['button', 'submit', 'reset', 'image'].includes(type)) return 'button';
      if (type === 'range') return 'slider';
      if (type === 'number') return 'spinbutton';
      return 'textbox';
    }
    return 'generic';
  };
  const name = (el: Element): string => {
    const labelled = el.getAttribute('aria-labelledby');
    if (labelled) {
      const names = labelled.split(/\s+/).map((id) => clean(document.getElementById(id)?.textContent)).filter(Boolean);
      if (names.length) return names.join(' ');
    }
    const aria = clean(el.getAttribute('aria-label'));
    if (aria) return aria;
    if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement || el instanceof HTMLSelectElement) {
      const labels = el.labels;
      if (labels?.length) return Array.from(labels, (label) => clean(label.textContent)).join(' ');
      if (el instanceof HTMLInputElement && ['button', 'submit', 'reset'].includes(el.type)) return el.value;
      return clean(el.getAttribute('placeholder'));
    }
    if (el instanceof HTMLImageElement) return clean(el.alt);
    if (el.localName === 'label') return '';
    if (role(el) === 'generic' && el.children.length) return clean(Array.from(el.childNodes).filter((node) => node.nodeType === Node.TEXT_NODE).map((node) => node.textContent).join(' '));
    return clean(el.textContent);
  };
  const interactive = (el: Element): boolean => ['button', 'link', 'textbox', 'checkbox', 'radio', 'combobox', 'slider', 'spinbutton', 'switch'].includes(role(el));
  const quote = (s: string): string => JSON.stringify(s);
  const particle = (s: string): string => {
    const last = Array.from(s).at(-1) ?? '';
    const c = last.charCodeAt(0);
    return (c >= 0xac00 && c <= 0xd7a3 ? (c - 0xac00) % 28 !== 0 : /[013678]/.test(last)) ? '을' : '를';
  };
  const attrs = (el: Element): string => {
    const out: string[] = [];
    if (el instanceof HTMLInputElement) {
      out.push(`type=${quote(el.type)}`);
      if (el.type === 'checkbox' || el.type === 'radio') out.push(el.checked ? 'checked' : 'unchecked');
      else if (el.value && el.type !== 'password' && el.type !== 'file') out.push(`value=${quote(el.value)}`);
    } else if (el instanceof HTMLTextAreaElement && el.value) out.push(`value=${quote(el.value)}`);
    if (el.hasAttribute('disabled')) out.push('disabled');
    if (el.getAttribute('aria-expanded') === 'true') out.push('expanded');
    if (el.getAttribute('aria-expanded') === 'false') out.push('collapsed');
    if (/^h[1-6]$/.test(el.localName)) out.push(`level=${el.localName.slice(1)}`);
    return out.length ? ` ${out.join(' ')}` : '';
  };
  const line = (el: Element, ref: string): string => {
    const n = name(el);
    return `${role(el)}${n ? ` ${quote(n)}` : ''} [${ref}]${attrs(el)}`;
  };
  const viewport = () => ({ w: window.innerWidth, h: window.innerHeight });
  const read = (input?: { filter?: 'all' | 'interactive'; depth?: number | null; ref?: string; maxChars?: number | null } | null): string => {
    const options = input ?? {};
    const root = options.ref ? element(options.ref) : document.body;
    const rows: Array<{ el?: Element; indent: number; literal?: string }> = [];
    const predicted = new Map<Element, string>();
    let predictedNext = next;
    const predict = (el: Element): string => {
      let ref = refs.get(el) ?? predicted.get(el);
      if (!ref) { ref = `ref_${predictedNext++}`; predicted.set(el, ref); }
      return ref;
    };
    const maxDepth = Math.max(0, options.depth ?? 15);
    const visit = (el: Element, depth: number, indent: number): void => {
      if (depth > maxDepth || ['script', 'style', 'noscript', 'template'].includes(el.localName)) return;
      if (el.localName === 'option') return;
      const shown = options.filter === 'interactive' ? interactive(el) : role(el) !== 'generic' || name(el) !== '';
      if (shown) rows.push({ el, indent });
      if (el instanceof HTMLSelectElement && shown && options.filter !== 'interactive' && depth < maxDepth) {
        for (const opt of Array.from(el.options)) rows.push({ indent: indent + 1, literal: `option ${quote(clean(opt.textContent))}${opt.selected ? ' (selected)' : ''} value=${quote(opt.value)}` });
      }
      for (const child of Array.from(el.children)) visit(child, depth + 1, indent + (shown ? 1 : 0));
    };
    if (root) visit(root, 0, 0);
    const v = viewport();
    const end = `Viewport: ${v.w}x${v.h}`;
    const lines = rows.map((row) => `${' '.repeat(row.indent)}${row.el ? line(row.el, predict(row.el)) : row.literal}`);
    const full = [...lines, end].join('\n');
    const max = Math.max(0, options.maxChars ?? 50000);
    if (full.length <= max) {
      for (const row of rows) if (row.el) refOf(row.el);
      return full;
    }
    const notice = `전체 크기: ${full.length}자`;
    const kept: string[] = [];
    for (let i = 0; i < lines.length; i++) {
      if ([...kept, lines[i], notice, end].join('\n').length > max) break;
      if (rows[i].el) refOf(rows[i].el!);
      kept.push(lines[i]);
    }
    return [...kept, notice, end].join('\n');
  };
  const text = (maxChars?: number | null): string => {
    const root = document.querySelector('article') ?? document.querySelector('main') ?? document.body;
    if (!root) return '';
    if (root instanceof HTMLElement && typeof root.innerText === 'string') {
      return root.innerText.trim().slice(0, Math.max(0, maxChars ?? 50000));
    }
    const copy = root.cloneNode(true) as Element;
    copy.querySelectorAll('script, style, noscript, template').forEach((el) => el.remove());
    return (copy.textContent ?? '').trim().slice(0, Math.max(0, maxChars ?? 50000));
  };
  const find = (query: string): string => {
    const words = clean(query).toLocaleLowerCase().split(/\s+/).filter(Boolean);
    const all = Array.from(document.body?.querySelectorAll('*') ?? []).filter((el) => !['script', 'style', 'noscript', 'template', 'option'].includes(el.localName));
    const matching = all.filter((el) => {
      const hay = `${role(el)} ${name(el)}`.toLocaleLowerCase();
      return words.some((word) => hay.includes(word));
    });
    const matched = new Set(matching);
    const rest = all.filter((el) => interactive(el) && !matched.has(el));
    const asked = rest.filter((el) => words.includes(role(el).toLocaleLowerCase()));
    const askedSet = new Set(asked);
    const ordered = [...matching, ...asked, ...rest.filter((el) => !askedSet.has(el))].slice(0, 20);
    return [`질문과 낱말이 겹치는 요소 ${matching.length}개, 그다음 물어본 종류이거나 화면에 보이는 컨트롤:`, ...ordered.map((el) => {
      const n = name(el);
      const short = n.length > 60 ? `${n.slice(0, 60)}…` : n;
      return `${role(el)}${short ? ` ${quote(short)}` : ''} [${refOf(el)}]`;
    })].join('\n');
  };
  const scrollTo = (ref: string): boolean => {
    const el = element(ref);
    el.scrollIntoView({ block: 'center', inline: 'center' });
    return true;
  };
  const point = (ref: string): { x: number; y: number } => {
    const el = element(ref);
    let rect = el.getBoundingClientRect();
    if (rect.left < 0 || rect.top < 0 || rect.right > window.innerWidth || rect.bottom > window.innerHeight) {
      el.scrollIntoView({ block: 'center', inline: 'center' });
      rect = el.getBoundingClientRect();
    }
    return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
  };
  const events = (el: Element): void => {
    el.dispatchEvent(new Event('input', { bubbles: true, composed: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  };
  const fill = (ref: string, value: string | boolean): string => {
    const el = element(ref);
    if (el instanceof HTMLInputElement && (el.type === 'checkbox' || el.type === 'radio')) {
      if (typeof value !== 'boolean') throw new Error('체크 칸에는 true 또는 false가 필요하다.');
      const before = el.checked;
      if (before !== value) el.click();
      if (el.checked !== value) throw new Error(`${ref} 체크 칸을 바꾸지 못했다.`);
      return `${ref} 체크 칸을 ${value ? '켰다' : '껐다'}(전: ${before ? '켜짐' : '꺼짐'}).`;
    }
    if (el instanceof HTMLSelectElement) {
      const option = Array.from(el.options).find((o) => o.value === String(value)) ?? Array.from(el.options).find((o) => clean(o.textContent) === String(value));
      if (!option) throw new Error(`${ref} 선택 항목이 없다.`);
      el.value = option.value;
      events(el);
      const label = clean(option.textContent);
      return `${ref}에서 ${quote(label)}${particle(label)} 선택했다.`;
    }
    if (el instanceof HTMLTextAreaElement || (el instanceof HTMLInputElement && !['file', 'button', 'submit', 'reset', 'image', 'hidden'].includes(el.type))) {
      el.value = String(value);
      events(el);
      return `${ref}에 ${quote(String(value))}${particle(String(value))} 넣었다.`;
    }
    throw new Error(`${ref}는 값을 넣을 수 있는 칸이 아니다.`);
  };
  type FileData = { name: string; type: string; base64: string };
  const filesOf = (files: FileData[]): DataTransfer => {
    const data = new DataTransfer();
    for (const file of files) {
      const binary = atob(file.base64);
      const bytes = Uint8Array.from(binary, (ch) => ch.charCodeAt(0));
      data.items.add(new File([bytes], file.name, { type: file.type }));
    }
    return data;
  };
  const setFiles = (ref: string, files: FileData[]): string => {
    const el = element(ref);
    if (!(el instanceof HTMLInputElement) || el.type !== 'file') throw new Error(`${ref}는 파일 칸이 아니다.`);
    el.files = filesOf(files).files;
    events(el);
    return `${ref}에 파일 ${files.length}개를 넣었다.`;
  };
  const dropFiles = (x: number, y: number, files: FileData[]): string => {
    const target = document.elementFromPoint(x, y);
    if (!target) throw new Error('그 자리에 요소가 없다.');
    const dataTransfer = filesOf(files);
    for (const type of ['dragenter', 'dragover', 'drop']) target.dispatchEvent(new DragEvent(type, { bubbles: true, cancelable: true, composed: true, clientX: x, clientY: y, dataTransfer }));
    return `(${x}, ${y})에 파일 ${files.length}개를 놓았다.`;
  };
  // 에이전트의 조작은 탭에 키보드 초점을 주지 않는다. 초점이 없는 페이지에서 WebKit은 요소의 `focusin` · `focusout`만 보내고
  // `focus` · `blur`는 보내지 않아, 초점을 받을 때 여는 달력이나 떠날 때 하는 검사가 돌지 않는다. 에이전트가 다룬 문서에서는 빠진 것을
  // 채우고, 그 뒤 사용자가 페이지를 눌러 진짜 `focus`가 오면 같은 요소에 두 번 알리지 않는다.
  let driven = false;
  let told: EventTarget | null = null;
  const drive = (): boolean => (driven = true);
  const fillFocus = (event: FocusEvent, type: 'focus' | 'blur'): void => {
    const target = event.target;
    if (!driven || document.hasFocus() || !(target instanceof Element) || (type === 'focus') === (told === target)) return;
    told = type === 'focus' ? target : null;
    target.dispatchEvent(new FocusEvent(type, { composed: true, relatedTarget: event.relatedTarget }));
  };
  window.addEventListener('focusin', (event) => fillFocus(event, 'focus'), true);
  window.addEventListener('focusout', (event) => fillFocus(event, 'blur'), true);
  window.addEventListener('focus', (event) => {
    if (!event.isTrusted || !(event.target instanceof Element)) return;
    if (driven && told === event.target) event.stopImmediatePropagation();
    told = event.target;
  }, true);
  window.addEventListener('blur', (event) => {
    if (event.isTrusted && told === event.target) told = null;
  }, true);
  (window as unknown as { __ab: unknown }).__ab = { read, text, find, point, scrollTo, fill, setFiles, dropFiles, viewport, refOf, drive };
  document.addEventListener('ergane-rec', (event) => {
    try {
      const rec: unknown = JSON.parse((event as CustomEvent<string>).detail);
      type MessagePort = { postMessage: (msg: unknown) => void };
      const frame = window as unknown as {
        webkit?: { messageHandlers?: { ergane?: MessagePort } };
        chrome?: { webview?: MessagePort };
      };
      const port = frame.webkit?.messageHandlers?.ergane ?? frame.chrome?.webview;
      port?.postMessage({ type: 'rec', rec });
    } catch { /* 페이지가 보낸 잘못된 JSON은 무시한다. */ }
  });
}
