// 문서 쪽의 뼈대와 본문 그리기. 본문은 ko.md · en.md이고 build.mjs가 content.js로 묶는다.
const REPO = 'https://github.com/h-taek/Ergane', PAGES = DOCS[KO ? 'ko' : 'en'], root = document.documentElement, HOME = `/?lang=${KO ? 'ko' : 'en'}`;
root.lang = KO ? 'ko' : 'en';
const svg = (d) => `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${d}</svg>`;
const COPY = svg('<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V6a2 2 0 0 1 2-2h8"/>'), OK = svg('<path d="M5 12.5l4.5 4.5L19 7.5"/>'), LENS = svg('<circle cx="11" cy="11" r="6.5"/><path d="M16 16l4 4"/>'), BARS = svg('<path d="M4 7h16M4 12h16M4 17h16"/>');
const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const inline = (s) => { const keep = [], hold = (h) => `\u0001${keep.push(h) - 1}\u0002`; return esc(s).replace(/\[\[(.+?)\]\]/g, (_, k) => hold(`<kbd>${k}</kbd>`)).replace(/`([^`]+)`/g, (_, c) => hold(`<code>${c}</code>`)).replace(/\[([^\]]+)\]\(([^)]+)\)/g, '<a href="$2">$1</a>').replace(/\*\*(.+?)\*\*/g, '<b>$1</b>').replace(/\u0001(\d+)\u0002/g, (_, i) => keep[i]); };
const plain = (s) => s.replace(/^@demo.*$/gm, '').replace(/^\|[-|]+\|$/gm, '').replace(/^```.*$/gm, '').replace(/^> \w+: /gm, '').replace(/^\d+\. |^- /gm, '').replace(/\[\[(.+?)\]\]/g, '$1').replace(/\[([^\]]+)\]\([^)]+\)/g, '$1').replace(/\*\*|`/g, '').replace(/\s*\|\s*/g, ' ').replace(/\s+/g, ' ').trim();
const heads = (p) => p.body.split('\n').filter((l) => l.startsWith('## ')).map((l) => l.slice(3));
function render(p) {
  let n = 0; const out = [], L2 = p.body.split('\n');
  for (let i = 0; i < L2.length; i++) {
    const l = L2[i], run = (re) => { const r = []; while (i < L2.length && re.test(L2[i])) r.push(L2[i++]); i--; return r; };
    if (!l.trim()) continue;
    if (l.startsWith('## ')) { n++; out.push(`<h2 id="s${n}"><a href="#/${p.id}/${n}">${inline(l.slice(3))}</a></h2>`); }
    else if (l.startsWith('```')) { const c = []; while (!L2[++i].startsWith('```')) c.push(L2[i]); out.push(`<div class="dcode"><pre tabindex="0"><code>${esc(c.join('\n'))}</code></pre><button aria-label="${L('Copy', '복사')}">${COPY}</button></div>`); }
    else if (l.startsWith('@demo')) { const [, set, k] = l.split(' '); out.push(`<figure class="ddemo"><div class="fit" role="img"><div class="app" data-set="${set}" data-k="${k}"></div></div></figure>`); }
    else if (l.startsWith('> ')) { const [, k, t] = l.match(/^> (\w+): (.*)$/); out.push(`<aside class="dnote ${k}"><b class="k">${k === 'warn' ? L('Warning', '주의') : L('Note', '참고')}</b>${inline(t)}</aside>`); }
    else if (l.startsWith('|')) { const [h, , ...rows] = run(/^\|/).map((r) => r.slice(1, -1).split('|').map((c) => inline(c.trim()))); out.push(`<div class="dtable"><table><thead><tr>${h.map((c) => `<th>${c}</th>`).join('')}</tr></thead><tbody>${rows.map((r) => `<tr>${r.map((c) => `<td>${c}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`); }
    else if (/^\d+\. /.test(l)) out.push(`<ol>${run(/^\d+\. /).map((x) => `<li>${inline(x.replace(/^\d+\. /, ''))}</li>`).join('')}</ol>`);
    else if (l.startsWith('- ')) out.push(`<ul>${run(/^- /).map((x) => `<li>${inline(x.slice(2))}</li>`).join('')}</ul>`);
    else out.push(`<p>${inline(l)}</p>`);
  }
  return out.join('');
}
document.body.insertAdjacentHTML('beforeend', `
<header class="dhead"><div>
  <a class="dlogo" href="${HOME}"><img src="assets/brand/icon-dark.png" alt="">Ergane <span>Docs</span></a>
  <button class="dsearch" aria-label="${L('Search docs', '문서 검색')}">${LENS}<span>${L('Search docs', '문서 검색')}</span><kbd>⌘K</kbd></button>
  <nav class="dlinks"><a href="${REPO}">GitHub</a><a class="get" href="${HOME}#get">${L('Download', '다운로드')}</a></nav>
  <button class="dmenu" aria-label="${L('Menu', '메뉴')}" aria-expanded="false">${BARS}</button>
</div></header>
<div class="dwrap"><nav class="dnav" aria-label="${L('Docs', '문서')}"></nav><main class="dmain"></main><nav class="dtoc" aria-label="${L('On this page', '이 페이지에서')}"></nav></div>
<dialog class="dfind" aria-label="${L('Search docs', '문서 검색')}"><input type="text" placeholder="${L('Search docs', '문서 검색')}" aria-label="${L('Search docs', '문서 검색')}" autocomplete="off" spellcheck="false"><div class="dres"></div></dialog>`);
const el = (s) => document.querySelector(s), nav = el('.dnav'), main = el('.dmain'), toc = el('.dtoc');
const groups = [...new Set(PAGES.map((p) => p.group))];
nav.innerHTML = groups.map((g) => `<h2>${g}</h2>${PAGES.filter((p) => p.group === g).map((p) => `<a href="#/${p.id}" data-id="${p.id}">${p.title}</a>`).join('')}`).join('') + `<div class="dlang"><a data-l="en" lang="en">English</a><a data-l="ko" lang="ko">한국어</a></div>`;
let cur, stages = [], watchers = [];
const menu = (on) => { root.classList.toggle('menu', on); el('.dmenu').setAttribute('aria-expanded', on); };
function demo(box) {
  const a = box.firstElementChild, set = { HERO, TOUR, CARDS }[a.dataset.set], scene = set[+a.dataset.k], card = set === CARDS, w = card ? (scene.big ?? 720) : SMALL ? 480 : 1100;
  box.setAttribute('aria-label', scene.name); a.classList.toggle('crop', card); a.style.width = `${w}px`; a.style.height = `${w * 0.6}px`;
  const size = () => { a.style.transform = `scale(${box.clientWidth / w})`; }, ro = new ResizeObserver(() => requestAnimationFrame(size)); ro.observe(box); size();
  const s = new Stage(a, scene), io = new IntersectionObserver(([e]) => (e.isIntersecting ? s.start() : s.stop()), { threshold: 0.05 }); io.observe(box); stages.push(s); watchers.push(ro, io);
}
function spy() { const hs = [...main.querySelectorAll('h2')]; let on = hs[0]; for (const h of hs) if (h.getBoundingClientRect().top < 130) on = h; if (innerHeight + scrollY > root.scrollHeight - 4) on = hs.at(-1); toc.querySelectorAll('a').forEach((a) => a.toggleAttribute('aria-current', a.dataset.s === on?.id)); }
function route() {
  const [, id, sec] = location.hash.split('/'), i = Math.max(0, PAGES.findIndex((p) => p.id === id)), p = PAGES[i];
  if (p !== cur) {
    cur = p; stages.forEach((s) => s.stop()); watchers.forEach((w) => w.disconnect()); stages = []; watchers = [];
    document.title = `${p.title} | Ergane Docs`; const a = PAGES[i - 1], b = PAGES[i + 1];
    main.innerHTML = `<p class="crumb">${p.group}</p><h1>${p.title}</h1><p class="lead">${inline(p.lead)}</p><div class="dbody">${render(p)}</div><nav class="dnext">${a ? `<a href="#/${a.id}"><span>${L('Previous', '이전')}</span>${a.title}</a>` : ''}${b ? `<a class="n" href="#/${b.id}"><span>${L('Next', '다음')}</span>${b.title}</a>` : ''}</nav>`;
    toc.innerHTML = `<b>${L('On this page', '이 페이지에서')}</b>${heads(p).map((h, k) => `<a href="#/${p.id}/${k + 1}" data-s="s${k + 1}">${inline(h)}</a>`).join('')}`;
    nav.querySelectorAll('[data-id]').forEach((x) => { if (x.dataset.id === p.id) { x.setAttribute('aria-current', 'page'); const r = x.getBoundingClientRect(), n = nav.getBoundingClientRect(); if (r.height && (r.top < n.top || r.bottom > n.bottom)) nav.scrollTop += r.top - n.top - n.height / 2; } else x.removeAttribute('aria-current'); });
    main.querySelectorAll('.ddemo .fit').forEach(demo);
  }
  nav.querySelectorAll('[data-l]').forEach((x) => { x.href = `?lang=${x.dataset.l}#/${p.id}`; x.toggleAttribute('aria-current', (x.dataset.l === 'ko') === KO); });
  menu(false); const t = sec && document.getElementById(`s${sec}`); if (t) t.scrollIntoView(); else scrollTo(0, 0); spy();
}
addEventListener('hashchange', route); addEventListener('scroll', spy, { passive: true }); route();
el('.dmenu').onclick = () => menu(!root.classList.contains('menu'));
// 같은 절을 다시 누르면 주소가 그대로라 hashchange가 없다
document.addEventListener('click', (e) => { const a = e.target.closest('a[href^="#/"]'); if (a && a.getAttribute('href') === location.hash) route(); });
main.addEventListener('click', async (e) => { const b = e.target.closest('.dcode button'); if (!b) return; await navigator.clipboard.writeText(b.previousElementSibling.textContent); b.innerHTML = OK; b.setAttribute('aria-label', L('Copied', '복사됨')); setTimeout(() => { b.innerHTML = COPY; b.setAttribute('aria-label', L('Copy', '복사')); }, 1500); });
// 검색: 쪽 제목, 절 제목, 본문 순으로 앞에 놓는다
const INDEX = PAGES.flatMap((p) => { const [top, ...secs] = p.body.split(/^## /m); return [{ p, n: 0, h: '', t: `${plain(p.lead)} ${plain(top)}` }, ...secs.map((s, i) => { const k = s.indexOf('\n'); return { p, n: i + 1, h: s.slice(0, k), t: plain(s.slice(k)) }; })]; });
const find = el('.dfind'), box = find.querySelector('input'), res = find.querySelector('.dres'); let at = 0;
const sel = (i) => { const as = [...res.querySelectorAll('a')]; if (!as.length) return; at = (i + as.length) % as.length; as.forEach((a, k) => a.setAttribute('aria-selected', k === at)); as[at].scrollIntoView({ block: 'nearest' }); };
function look() {
  const ws = box.value.toLowerCase().split(/\s+/).filter(Boolean), mark = (s) => { let r = esc(s); for (const w of ws) r = r.replace(new RegExp(esc(w).replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + '(?![^<]*>)', 'gi'), '<mark>$&</mark>'); return r; };
  const hits = !ws.length ? PAGES.slice(0, 6).map((p) => INDEX.find((x) => x.p === p)) : INDEX.map((x) => { const T = x.p.title.toLowerCase(), H = x.h.toLowerCase(), B = x.t.toLowerCase(); if (!ws.every((w) => T.includes(w) || H.includes(w) || B.includes(w))) return null; return [ws.reduce((a, w) => a + (T.includes(w) ? (x.n ? 3 : 10) : 0) + (H.includes(w) ? 6 : 0) + (B.includes(w) ? 1 : 0), 0), x]; }).filter(Boolean).sort((a, b) => b[0] - a[0]).slice(0, 12).map((x) => x[1]);
  res.innerHTML = hits.length ? hits.map((x) => { const k = ws.length ? Math.max(0, x.t.toLowerCase().indexOf(ws[0]) - 24) : 0; return `<a href="#/${x.p.id}${x.n ? `/${x.n}` : ''}"><b>${mark(x.p.title)}${x.h ? ` <i>› ${mark(plain(x.h))}</i>` : ''}</b><span>${k ? '… ' : ''}${mark(x.t.slice(k, k + 130))}</span></a>`; }).join('') : `<p>${L('No results', '검색 결과가 없습니다')}</p>`; sel(0); res.scrollTop = 0;
}
const openFind = () => { if (find.open) return; box.value = ''; look(); find.showModal(); box.focus(); };
box.oninput = look; el('.dsearch').onclick = openFind;
box.onkeydown = (e) => { if (e.isComposing) return; if (e.key === 'ArrowDown') { e.preventDefault(); sel(at + 1); } else if (e.key === 'ArrowUp') { e.preventDefault(); sel(at - 1); } else if (e.key === 'Enter') { e.preventDefault(); res.querySelectorAll('a')[at]?.click(); } };
find.onclick = (e) => { if (e.target === find || e.target.closest('a')) find.close(); };
addEventListener('keydown', (e) => { if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') { e.preventDefault(); openFind(); } });
