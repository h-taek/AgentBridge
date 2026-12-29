// 별자리 같은 코드 그래프: 앱의 그래프 코드가 그린다. 터미널에서 물으면 그 파일에서 한 단계씩 번져 나간다
function startImpact() {
  const box = $('sky'), cv = box.querySelector('canvas'), g = new SKY.GraphScene(cv), dirs = [...new Set(GFILES.map(SKY.folderOf))], users = GFILES.map(() => []); GLINKS.forEach(([a, b]) => users[b].push(a));
  const size = () => g.resize(cv.clientWidth, cv.clientHeight); g.setStyle('goldenLights'); size(); g.setData({ files: GFILES.map((path) => ({ path, symbols: 6 })), links: GLINKS });
  const lay = SKY.createLayout({ folders: Int32Array.from(GFILES, (f) => dirs.indexOf(SKY.folderOf(f))), links: Int32Array.from(GLINKS.flat()) }), put = (now) => { const p = Float32Array.from(lay.at), w = Math.max(1, Math.min(1.6, cv.clientWidth / cv.clientHeight)); for (let i = 0; i < p.length; i += 2) p[i] *= w; g.setPositions(p, now); };
  const zoom = () => cv.getBoundingClientRect().width / cv.clientWidth; // 좁은 화면에서는 줄여 보인다. 이름은 줄지 않게 되돌린다
  const tell = box.querySelector('.trace'); let grown = false, turn = 0;
  const grow = async () => { grown = true; for (let more = true; more; await new Promise(requestAnimationFrame)) { for (let n = 0; more && n < (STILL ? 1e5 : 4); n++) more = lay.step(); put(STILL); } };
  // 번짐: 고른 파일에서 어둠이 물결처럼 퍼지고, 엣지가 뻗어 닿은 파일이 켜지고, 거기서 다시 뻗는다
  const over = box.querySelector('.over'), c = over.getContext('2d'), ease = (t) => 1 - (1 - Math.max(0, Math.min(1, t))) ** 3; let act = null, frame = 0;
  const spot = (i) => [g.sx(g.at[i * 2]), g.sy(g.at[i * 2 + 1])];
  function paint(t) {
    frame = 0; const W = cv.clientWidth, H = cv.clientHeight, k = Math.min(devicePixelRatio || 1, 2); if (over.width !== Math.round(W * k) || over.height !== Math.round(H * k)) { over.width = Math.round(W * k); over.height = Math.round(H * k); }
    c.setTransform(k, 0, 0, k, 0, 0); c.clearRect(0, 0, W, H); if (!act) return; const a = act, now = STILL ? 1e15 : t, out = a.out ? 1 - (now - a.out) / 500 : 1; if (out <= 0) { act = null; return; }
    const [ox, oy] = spot(a.first), wave = (now - a.t0) / 1700;
    if (wave < 1) { const r = wave * wave * (3 - 2 * wave) * (Math.hypot(Math.max(ox, W - ox), Math.max(oy, H - oy)) + 220), q = c.createRadialGradient(ox, oy, Math.max(0, r - 220), ox, oy, r + 1); q.addColorStop(0, '#000'); q.addColorStop(1, '#0000'); c.drawImage(a.snap, 0, 0, W, H); c.globalCompositeOperation = 'destination-out'; c.fillStyle = q; c.fillRect(0, 0, W, H); c.globalCompositeOperation = 'source-over'; }
    c.globalAlpha = out; c.strokeStyle = '#f7ead0'; c.fillStyle = '#fff'; c.lineWidth = 1.25; c.lineCap = 'round'; c.beginPath(); const tips = [];
    for (const [u, v, from, ms] of a.edges) { const p = ease((now - from) / ms); if (now < from) continue; const [x0, y0] = spot(u), [x1, y1] = spot(v), x = x0 + (x1 - x0) * p, y = y0 + (y1 - y0) * p; c.moveTo(x0, y0); c.lineTo(x, y); if (p < 0.995) tips.push([x, y]); }
    c.stroke(); for (const [x, y] of tips) { c.beginPath(); c.arc(x, y, 2, 0, 7); c.fill(); }
    let count = -1; const names = [], taken = [];
    for (const [i, at] of a.lit) { const p = (now - at) / 420; if (p < 0) continue; count++; const [x, y] = spot(i), r = g.dotRadius(i), q = Math.min(1, p); c.beginPath(); c.arc(x, y, r * (ease(q) + 0.7 * Math.sin(Math.PI * q)), 0, 7); c.fill(); if (p < 2.2) { c.globalAlpha = out * 0.5 * (1 - p / 2.2); c.lineWidth = 1; c.beginPath(); c.arc(x, y, r + (i === a.first ? 46 : 16) * ease(p / 2.2), 0, 7); c.stroke(); c.globalAlpha = out; } names.push([i, x, y + r + 14 / zoom(), ease(p - 0.3)]); }
    c.textAlign = 'center'; c.lineJoin = 'round'; c.strokeStyle = '#0b0b0b'; c.lineWidth = 5; const u = 1 / zoom(); c.font = `400 ${11.5 * u}px Pretendard, system-ui, sans-serif`;
    for (const [i, x, y, p] of names) { const n = GFILES[i].split('/').pop(), w = c.measureText(n).width / 2 + 3, b = [x - w, y - 11.5 * u, x + w, y + 3 * u]; if (taken.some((d) => d[0] < b[2] && d[2] > b[0] && d[1] < b[3] && d[3] > b[1])) continue; taken.push(b); c.globalAlpha = out * p; c.strokeText(n, x, y); c.fillStyle = '#efe6d0'; c.fillText(n, x, y); }
    c.globalAlpha = 1; if (!a.out && a.step) tell.children[1].textContent = L(`${count} files affected within ${a.step} step${a.step > 1 ? 's' : ''}`, `${a.step}단계까지 영향받는 파일 ${count}개`);
    frame = requestAnimationFrame(paint);
  }
  const begin = (first) => { const snap = document.createElement('canvas'); snap.width = cv.width; snap.height = cv.height; snap.getContext('2d').drawImage(cv, 0, 0); const t0 = performance.now(); act = { first, t0, snap, step: 0, lit: new Map([[first, t0]]), edges: [] }; g.setMatches({ files: [], functions: [] }); cancelAnimationFrame(frame); paint(t0); };
  // 한 단계: 앞 단계의 파일에서 다음 단계의 파일로 엣지가 뻗는다. 먼 곳일수록 늦게 닿는다
  const spread = (from, to, step) => { const now = performance.now(), prev = new Set(from), next = new Set(to), had = new Set(act.lit.keys()), far = Math.max(cv.clientWidth, cv.clientHeight) * 0.6, late = [], hit = new Map(); act.step = step;
    for (const [a, b] of GLINKS) { const u = next.has(a) ? b : a, v = u === a ? b : a; if (!next.has(v)) continue; if (prev.has(u)) { const [x0, y0] = spot(u), [x1, y1] = spot(v), ms = 420 + 520 * Math.min(1, Math.hypot(x1 - x0, y1 - y0) / far); act.edges.push([u, v, now, ms]); hit.set(v, Math.min(hit.get(v) ?? Infinity, now + ms * 0.8)); } else if (had.has(u) || next.has(u)) late.push([u, v]); }
    [...hit].sort((x, y) => x[1] - y[1]).forEach(([i, at]) => act.lit.set(i, at)); late.forEach(([u, v]) => act.edges.push([u, v, Math.max(act.lit.get(u), act.lit.get(v)), 420])); };
  const dark = () => { tell.classList.remove('on'); if (!act || act.out) { if (!act) g.setMatches(null); return; } act.out = performance.now(); g.setMatches(null); if (!STILL) cv.animate([{ opacity: 0.2 }, { opacity: 1 }], { duration: 900, easing: 'ease-out' }); };
  const picks = ['src/i18n/currency.ts', 'src/booking/types.ts'];
  const scene = { html: () => crop('', term('t', 'claude')), async run(s) {
    const pick = picks[turn++ % picks.length], first = GFILES.indexOf(pick), rings = [[first]], seen = new Set([first]); for (let n = 0; n < 3; n++) { const next = [...new Set(rings.at(-1).flatMap((i) => users[i]))].filter((i) => !seen.has(i)); next.forEach((i) => seen.add(i)); rings.push(next); } const all = rings.slice(1).flat(), light = (n) => { if (n) spread(rings[n - 1], rings[n], n); else begin(first); tell.classList.add('on'); tell.children[0].textContent = pick; if (!n) tell.children[1].textContent = L('If this file changes', '이 파일을 고치면'); };
    s.after(dark); dark(); await s.ask('#t', L(`What does changing ${pick.split('/').pop()} affect?`, `${pick.split('/').pop()} 고치면 어디가 영향받아?`)); light(0); await s.wait(1500);
    const d = s.line('#t', did('claude', 'Bash', `ergane graph impact ${pick}`, '', true)); for (let n = 1; n <= 3; n++) { light(n); await s.wait(1400); } d.innerHTML = did('claude', 'Bash', `ergane graph impact ${pick}`, `${all.slice(0, 5).map((i) => GFILES[i]).join('<br>')}<br>… +${all.length - 5} lines`); roll(s.q('#t')); await s.wait(900);
    await s.say('#t', L(`${rings[1].length} files use it directly, and ${all.length} are affected in all.`, `직접 쓰는 파일은 ${rings[1].length}개이고, 이어진 곳까지 모두 ${all.length}개가 영향받습니다.`), 3200); } };
  const ask = $('gask'); fit(ask, 560, 0.72); const st = new Stage(ask, scene); watch(ask.parentElement, () => st.start(), () => { st.stop(); dark(); });
  new IntersectionObserver(([e]) => { if (e.isIntersecting && !grown) grow(); }, { rootMargin: '300px' }).observe(box);
  new ResizeObserver(() => { size(); if (grown) put(true); }).observe(cv);
}
