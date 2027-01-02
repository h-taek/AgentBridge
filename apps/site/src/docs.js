// 정적 Docs 쪽의 인터랙션: 시연, 목차 현재 절 표시, 모바일 메뉴, 코드 복사, 검색(⌘K).
(() => {
  const root = document.documentElement, lang = root.lang === 'ko' ? 'ko' : 'en', ko = lang === 'ko';
  const base = ko ? '/ko/docs/' : '/docs/', L2 = (en, kr) => (ko ? kr : en);
  const el = (s) => document.querySelector(s), nav = el('.dnav'), main = el('.dmain'), toc = el('.dtoc');
  const svg = (d) => `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${d}</svg>`;
  const COPY = svg('<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V6a2 2 0 0 1 2-2h8"/>');
  const OK = svg('<path d="M5 12.5l4.5 4.5L19 7.5"/>');
  const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

  const active = nav?.querySelector('[aria-current="page"]');
  if (active && nav) {
    const r = active.getBoundingClientRect(), n = nav.getBoundingClientRect();
    if (r.height && (r.top < n.top || r.bottom > n.bottom)) nav.scrollTop += r.top - n.top - n.height / 2;
  }

  const menu = (on) => { root.classList.toggle('menu', on); el('.dmenu')?.setAttribute('aria-expanded', on); };
  el('.dmenu')?.addEventListener('click', () => menu(!root.classList.contains('menu')));
  nav?.addEventListener('click', (e) => { if (e.target.closest('a')) menu(false); });

  if (typeof Stage === 'function' && main) {
    main.querySelectorAll('.ddemo .fit').forEach((box) => {
      const a = box.firstElementChild, set = { HERO, TOUR, CARDS }[a.dataset.set], scene = set?.[+a.dataset.k];
      if (!scene) return;
      const card = set === CARDS, w = card ? (scene.big ?? 720) : SMALL ? 480 : 1100;
      box.setAttribute('aria-label', scene.name); a.classList.toggle('crop', card); a.style.width = `${w}px`; a.style.height = `${w * 0.6}px`;
      const size = () => { a.style.transform = `scale(${box.clientWidth / w})`; };
      new ResizeObserver(() => requestAnimationFrame(size)).observe(box); size();
      const s = new Stage(a, scene);
      new IntersectionObserver(([e]) => (e.isIntersecting ? s.start() : s.stop()), { threshold: 0.05 }).observe(box);
    });
  }

  function spy() {
    if (!main || !toc) return;
    const hs = [...main.querySelectorAll('h2[id]')];
    let on = hs[0];
    for (const h of hs) if (h.getBoundingClientRect().top < 130) on = h;
    if (innerHeight + scrollY > root.scrollHeight - 4) on = hs.at(-1);
    toc.querySelectorAll('a').forEach((a) => a.toggleAttribute('aria-current', a.dataset.s === on?.id));
  }
  addEventListener('scroll', spy, { passive: true });
  spy();

  main?.addEventListener('click', async (e) => {
    const b = e.target.closest('.dcode button'); if (!b) return;
    await navigator.clipboard.writeText(b.previousElementSibling.textContent);
    b.innerHTML = OK; b.setAttribute('aria-label', L2('Copied', '복사됨'));
    setTimeout(() => { b.innerHTML = COPY; b.setAttribute('aria-label', L2('Copy', '복사')); }, 1500);
  });

  // 검색 색인은 검색창을 처음 열 때 언어별 JSON 한 파일만 내려받는다.
  const find = el('.dfind'), box = find?.querySelector('input'), res = find?.querySelector('.dres');
  let index = null, loading = null, at = 0;
  const sel = (i) => {
    const as = [...res.querySelectorAll('a')]; if (!as.length) return;
    at = (i + as.length) % as.length;
    as.forEach((a, k) => a.setAttribute('aria-selected', k === at));
    as[at].scrollIntoView({ block: 'nearest' });
  };
  async function loadIndex() {
    if (index) return index;
    if (!loading) loading = fetch(`/assets/docs-search-${lang}.json`).then((r) => r.json()).then((d) => (index = d));
    return loading;
  }
  function look() {
    if (!index) return;
    const ws = box.value.toLowerCase().split(/\s+/).filter(Boolean);
    const mark = (s) => { let r = esc(s); for (const w of ws) r = r.replace(new RegExp(esc(w).replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + '(?![^<]*>)', 'gi'), '<mark>$&</mark>'); return r; };
    const hits = !ws.length
      ? index.top.map((id) => index.items.find((x) => x.id === id && !x.n)).filter(Boolean)
      : index.items.map((x) => {
          const T = x.t.toLowerCase(), H = x.h.toLowerCase(), B = x.b.toLowerCase();
          if (!ws.every((w) => T.includes(w) || H.includes(w) || B.includes(w))) return null;
          return [ws.reduce((a, w) => a + (T.includes(w) ? (x.n ? 3 : 10) : 0) + (H.includes(w) ? 6 : 0) + (B.includes(w) ? 1 : 0), 0), x];
        }).filter(Boolean).sort((a, b) => b[0] - a[0]).slice(0, 12).map((x) => x[1]);
    res.innerHTML = hits.length
      ? hits.map((x) => {
          const k = ws.length ? Math.max(0, x.b.toLowerCase().indexOf(ws[0]) - 24) : 0;
          return `<a href="${base}${x.id}/${x.n ? `#s${x.n}` : ''}"><b>${mark(x.t)}${x.h ? ` <i>› ${mark(x.h)}</i>` : ''}</b><span>${k ? '… ' : ''}${mark(x.b.slice(k, k + 130))}</span></a>`;
        }).join('')
      : `<p>${L2('No results', '검색 결과 없음')}</p>`;
    sel(0); res.scrollTop = 0;
  }
  const openFind = async () => {
    if (!find || find.open) return;
    box.value = ''; find.showModal(); box.focus();
    await loadIndex(); look();
  };
  if (find && box && res) {
    box.oninput = look;
    el('.dsearch')?.addEventListener('click', openFind);
    box.onkeydown = (e) => {
      if (e.isComposing) return;
      if (e.key === 'ArrowDown') { e.preventDefault(); sel(at + 1); }
      else if (e.key === 'ArrowUp') { e.preventDefault(); sel(at - 1); }
      else if (e.key === 'Enter') { e.preventDefault(); res.querySelectorAll('a')[at]?.click(); }
    };
    find.onclick = (e) => { if (e.target === find || e.target.closest('a')) find.close(); };
    addEventListener('keydown', (e) => { if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') { e.preventDefault(); openFind(); } });
  }
})();
