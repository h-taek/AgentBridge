// 소개 페이지 인터랙션: 정적 HTML 뼈대 위에 시연, 재생바, 확대 모달, 캐릭터, WebGL 실을 붙인다.
const $ = (id) => document.getElementById(id);
const pg = $('page');
const HERO_LEN = {
  en: { desk: [19870, 43200, 18500, 14150, 11016, 12800], mob: [15220, 43200, 16850, 14150, 11016, 10650] },
  ko: { desk: [20116, 43882, 18500, 14150, 11074, 12936], mob: [15466, 43882, 16850, 14150, 11074, 10786] },
};

if (STILL) $('player')?.classList.add('still');
document.querySelectorAll('[data-set-lang]').forEach((a) => {
  a.addEventListener('click', () => { try { localStorage.setItem('ergane-lang', a.dataset.setLang); } catch {} });
});

// 시연 창: 실제 크기(첫 창 8:5, 나머지 5:3)로 그리고 칸 폭에 맞춰 통째로 줄인다.
function fit(app, w, r = 0.6) {
  app.style.width = `${w}px`; app.style.height = `${w * r}px`; app.parentElement.style.aspectRatio = 1 / r;
  app.ro?.disconnect();
  app.ro = new ResizeObserver(([e]) => { app.style.transform = `scale(${e.contentRect.width / w})`; });
  app.ro.observe(app.parentElement);
}
const heroSize = () => (SMALL ? [480, 0.6] : [1600, 0.625]), fitHero = () => fit($('hero'), ...heroSize());
fitHero();
document.querySelectorAll('.card-stage').forEach((e) => fit(e, 560));

if (!STILL) {
  const io = new IntersectionObserver((es) => es.forEach(({ isIntersecting, target: t }) => {
    if (!isIntersecting) return; io.unobserve(t); t.classList.replace('far', 'come');
    t.addEventListener('animationend', (e) => { if (e.target === t) t.classList.remove('come'); });
  }));
  document.querySelectorAll('.cards .fit, .leg').forEach((t) => { t.classList.add('far'); io.observe(t); });
}
function watch(el, on, off) { new IntersectionObserver(([e]) => (e.isIntersecting ? on() : off()), { threshold: 0.05 }).observe(el); }
function near(el, fn, margin = '500px') {
  if (!el) return;
  let ran = false;
  const go = () => { if (ran) return; ran = true; io.disconnect(); fn(); };
  const r = el.getBoundingClientRect();
  if (r.top < innerHeight + 500 && r.bottom > -500) { ran = true; fn(); return; }
  const io = new IntersectionObserver(([e]) => { if (e.isIntersecting) go(); }, { rootMargin: margin });
  io.observe(el);
}

function tabs(boxId, stageId, scenes, attr, auto) {
  const el = $(stageId), btns = [...document.querySelectorAll(`#${boxId} button`)];
  let seen = false, stage, now = 0, paused = false;
  const go = (i, from = 0) => {
    now = i;
    stage?.stop(); btns.forEach((b, k) => b.setAttribute(attr, k === i));
    stage = new Stage(el, scenes[i], auto ? () => { go((i + 1) % scenes.length); return true; } : undefined, auto ? (t) => auto(now, t) : undefined);
    stage.pause(paused); stage.clock = from;
    if (seen) stage.start(from); else el.innerHTML = scenes[i].html();
  };
  btns.forEach((b, i) => { b.onclick = () => go(i); });
  go(0);
  watch(el.parentElement, () => { seen = true; stage.start(auto ? stage.clock : 0); }, () => { seen = false; stage.stop(); });
  return { go, seek: (i, ms) => (i === now && seen ? stage.seek(ms) : go(i, ms)), pause: (on) => { paused = on; stage.pause(on); }, at: () => [now, stage.clock] };
}

// 재생바: 장면 버튼과 한 몸이다. 버튼마다 바로 밑에 그 장면의 진행 막대가 붙어 한 줄의 시간축을 이룬다.
const heroDur = () => HERO_LEN[KO ? 'ko' : 'en'][SMALL ? 'mob' : 'desk'];
const len = [...heroDur()], mmss = (ms) => `${Math.floor(ms / 60000)}:${String(Math.floor(ms / 1000) % 60).padStart(2, '0')}`;
const cells2 = [...$('track').children], before = (i) => len.slice(0, i).reduce((a, b) => a + b, 0);
let shown = -1, said = '';
function tick(i, t) {
  if (i !== shown) { shown = i; const r = $('rail'), b = $('htabs').children[i]; r.scrollTo({ left: b.offsetLeft - (r.clientWidth - b.offsetWidth) / 2, behavior: 'smooth' }); }
  if (!len.at(-1)) return; const all = before(len.length), v = before(i) + Math.min(t, len[i]);
  cells2.forEach((c, k) => { c.firstChild.style.transform = `scaleX(${k < i ? 1 : k > i ? 0 : Math.min(1, t / len[i])})`; });
  const s = `${mmss(v)} / ${mmss(all)}`; if (s !== said) { said = s; $('track').setAttribute('aria-valuemax', Math.round(all / 1000)); $('track').setAttribute('aria-valuenow', Math.round(v / 1000)); $('track').setAttribute('aria-valuetext', `${HERO[i].name}, ${s}`); }
}
window.goHero = tabs('htabs', 'hero', HERO, 'aria-selected', tick);
tick(0, 0);
if (!STILL) (() => {
  const track = $('track'); let held = false;
  const to = (v) => { v = Math.max(0, Math.min(before(len.length) - 50, v)); let i = 0; while (i < len.length - 1 && v >= len[i]) v -= len[i++]; goHero.seek(i, v); tick(i, v); };
  let want = null; const drag = (e) => { const go = want === null; want = e.clientX; if (go) requestAnimationFrame(() => { const x = want; want = null; if (!len.at(-1)) return; for (let i = 0; i < len.length; i++) { const b = cells2[i].getBoundingClientRect(); if (x < b.right + 2 || i === len.length - 1) { to(before(i) + Math.max(0, Math.min(0.999, (x - b.left) / b.width)) * len[i]); return; } } }); };
  track.onpointerdown = (e) => { held = true; track.setPointerCapture(e.pointerId); goHero.pause(true); drag(e); };
  track.onpointermove = (e) => { if (held) drag(e); };
  track.onpointerup = track.onpointercancel = () => { held = false; requestAnimationFrame(() => goHero.pause(false)); };
  track.onkeydown = (e) => { const d = { ArrowLeft: -3000, ArrowRight: 3000 }[e.key]; if (!d) return; e.preventDefault(); const [i, t] = goHero.at(); to(before(i) + t + d); };
  window.measure = async () => { const [w, r] = heroSize(); for (let i = 0; i < len.length; i++) len[i] = await Stage.length(HERO[i], w, w * r); tick(...goHero.at()); };
})();

let redraw = () => {};
addEventListener('resize', () => {
  if (!innerWidth || phone() === SMALL) return;
  SMALL = phone(); fitHero(); goHero.go(goHero.at()[0]); redraw();
  if (!STILL) { heroDur().forEach((v, i) => { len[i] = v; }); tick(...goHero.at()); }
});

// 첫 화면은 제자리에 남고 아래 구획이 그 위를 덮으며 올라온다. 화면보다 길면 끝까지 보인 뒤에 멈춘다.
(() => {
  const el = document.querySelector('.stagew'), set = () => { el.style.top = `${Math.min(document.querySelector('.top .wrap').offsetHeight, innerHeight - el.offsetHeight)}px`; };
  new ResizeObserver(() => requestAnimationFrame(set)).observe(el); addEventListener('resize', set);
})();

// 아래 구획의 무거운 시연과 그래프는 화면에 가까워질 때 초기화한다.
near($('features'), () => { redraw = startWeave(); });
near($('sky'), () => { startImpact(); });
document.querySelectorAll('.card-stage').forEach((el, i) => { const s = new Stage(el, CARDS[i]); watch(el.parentElement, () => s.start(), () => s.stop()); });

// 시연을 누르면 화면 가득 크게 연다. 칸이 이미 화면 폭인 좁은 화면에서는 열지 않는다.
(() => {
  const d = document.createElement('dialog'); d.className = 'big'; d.tabIndex = -1; d.innerHTML = `<button class="shut" aria-label="${L('Close', '닫기')}">${icon('x', 20)}</button><div class="fit"><div class="app"></div></div><div class="cap"><h3></h3><p></p></div>`; document.body.append(d);
  let s, busy = false; const root = document.documentElement;
  const close = () => { if (busy || !d.open) return; busy = true; d.classList.add('bye'); setTimeout(() => { s.stop(); d.close(); d.classList.remove('bye'); root.classList.remove('locked'); d.querySelector('.app').innerHTML = ''; busy = false; }, STILL ? 0 : 200); };
  const open = (scene, w, r, crop) => { const a = d.querySelector('.app'); d.style.setProperty('--r', 1 / r); a.classList.toggle('crop', crop); d.querySelector('h3').textContent = scene.name; d.querySelector('p').textContent = scene.text; d.setAttribute('aria-label', scene.name); root.classList.add('locked'); d.showModal(); d.focus(); fit(a, w, r); s = new Stage(a, scene); s.start(); };
  d.addEventListener('cancel', (e) => { e.preventDefault(); close(); }); d.onclick = (e) => { if (e.target === d || e.target.closest('.shut')) close(); };
  const hook = (el, get) => { el.classList.add('zoom'); el.tabIndex = 0; el.setAttribute('role', 'button'); el.setAttribute('aria-label', L('View larger', '크게 보기')); el.insertAdjacentHTML('beforeend', '<span class="grow"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 4h6v6M20 4l-7 7M10 20H4v-6M4 20l7-7"/></svg></span>'); const go = () => { if (innerWidth > 900) open(...get()); }; el.onclick = go; el.onkeydown = (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); go(); } }; };
  document.querySelectorAll('.card-stage').forEach((e, i) => hook(e.parentElement, () => [CARDS[i], CARDS[i].big ?? 760, 0.6, true]));
})();

// 시연 구획이 맨 위 줄에 닿으면 맨 위 줄도 밤이 된다. 맨 위 줄의 다운로드는 그때부터 마지막 장면의 다운로드가 보이기 전까지만 나온다. 한 화면에 하나만 보인다.
(() => { const top = document.querySelector('.top'), band = document.querySelector('.band'), f = () => { const n = band.getBoundingClientRect().top < 92; top.classList.toggle('night', n); $('topdl').classList.toggle('off', !n); }; addEventListener('scroll', f, { passive: true }); addEventListener('resize', f); f(); })();

// 실제 캐릭터 그림(packages/ui boardSprites.ts) — 보이는 동안에만 움직인다.
(() => {
  const box = document.querySelector('.relay'); if (!box) return;
  const pal = { run: '#5cc8ff', wait: '#ff5f57', done: '#5fd38d', quiet: '#f2b544', idle: '#8c92a6', fail: '#ff5f57' };
  let f = 0, iv = 0;
  const draw = () => box.querySelectorAll('.leg canvas').forEach((c, i) => drawSprite(c.getContext('2d'), c.dataset.h, i < 2 ? 'done' : 'running', f, pal, hatFor(c.dataset.id)));
  draw();
  if (!STILL) watch(box, () => { if (!iv) iv = setInterval(() => { f++; draw(); }, 125); }, () => { clearInterval(iv); iv = 0; });
})();

// 실이 지나는 길. 점마다의 값은 thread.js의 build에 적어 둔 순서다. 넓게 흩어져 시작해 카드마다 모이고, 그래프 위에서 사라졌다가 FAQ 위에서 금실로 다시 나온다
const silkWaypoints = () => {
  let cut, finish; const W = pg.clientWidth, small = W <= 900, all = [...document.querySelectorAll('.leg')]; if (all.length < 3) return;
  const box = (q) => { const e = typeof q === 'string' ? document.querySelector(q) : q; let l = 0, t = 0; for (let n = e; n && n !== pg; n = n.offsetParent) { l += n.offsetLeft; t += n.offsetTop; } return { l, t, r: l + e.offsetWidth, b: t + e.offsetHeight, x: l + e.offsetWidth / 2 }; };
  const leg = all.map(box), way = [small ? [leg[0].x, leg[0].t - 215, W * 0.5] : [W * 0.62, box('.band').b - 70, W * 0.62]];
  // 넓은 화면에서는 카드의 가운데만 지난다. 강물처럼 굽이친다.
  if (small) leg.forEach((b, i) => way.push([b.x, b.t + 50, i ? 0 : 6], [b.x, b.b - 50, 4])); else leg.forEach((b, i) => way.push([b.x, (b.t + b.b) / 2, i ? 2 : 5, 0, 0, 0, 0, [0, -0.07, 0.06][i]]));
  if (small) way.push([leg[2].x, leg[2].b - 30, 0]);
  else {
    const a = box('.wv.a'), b0 = box('.wv.b0'), b1 = box('.wv.b1'), z = box('.wv.c'), ln = b1.x - b0.x, s = box('.sky'), f = box('.faq'), mx = W * 0.741, by = box('.finale').t + document.querySelector('.paint').offsetTop + W * 0.0724, wt = box('.weights');
    way.push([b1.x, a.t + 10, 3], [b1.x, a.t + 60, 2, 1], [b1.x, a.b - 110, 2, 1], [b1.x, a.b - 70, 2], [b1.x, b1.t + 60, 2, 0, 0, ln], [b1.x, b1.b - 60, 2, 0, 0, ln], [b1.x, z.t + 70, 2], [b1.x, z.t + 110, 2, 1], [b1.x, z.b - 70, 3, 1], [b1.x, z.b - 20, 4],
      [b1.x, z.b + 20, 3], [b1.x, s.t + 20, 3, 1], [b1.x, s.t + 220, 4, 1], // 그래프에서 사라진 실은 FAQ 위의 가운데에서 금실로 다시 나온다
      [W / 2, wt.b + 40, 4, 1, 0, 0, 1], [W / 2, f.t - 60, 6, 0, 0, 0, 1], [W / 2, f.b - 60, 12, 0, 0, 0, 0.9], [mx, by - 270, 13, 0, 0, 0, 0.7], [mx, by + W * 0.03 + 30, W * 0.071, 0, 1, 0, 0.6]);
    // 베틀 가로대의 높이와 기울기는 그림(loom.jpg)에서 잰 값이다
    cut = [by, mx, -0.353]; finish = by;
  }
  return { way, sway: small ? null : [leg[0].b, box('.sky').t, box('.weave').t - 110], joins: [1, 2].map((k) => (leg[k].t + leg[k].b) / 2), scale: small ? 0.7 : 1.15, finish, cut, born: small ? [leg[0].t - 215, 150] : [box('.band').b, Math.min(320, (leg[0].t - box('.band').b) * 0.8)] };
};
(() => {
  const relayEl = document.querySelector('.relay'); if (!relayEl) return;
  let started = false;
  const start = () => { if (started) return; started = true; silk($('thread'), pg, silkWaypoints, STILL); };
  if (relayEl.getBoundingClientRect().top < innerHeight + 600) start();
  else near(relayEl, start, '600px');
})();
