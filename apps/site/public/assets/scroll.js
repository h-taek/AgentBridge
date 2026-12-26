// 메인, 브랜드, Docs가 함께 쓰는 스크롤. 휠 한 칸을 한 번에 뛰지 않고 여러 장면에 나눠 미끄러지게 한다. 키보드·스크롤바·링크 이동은 브라우저에 맡긴다.
if (!matchMedia('(prefers-reduced-motion: reduce)').matches) (() => {
  let pos = 0, goal = 0, last = 0, on = false, v = 0, seen = 0;
  const stop = () => { on = false; };
  const step = (t) => { // 용수철처럼 따라간다. 속도가 끊기지 않아 부드럽게 출발해 부드럽게 멈추고, 이어 굴리면 그대로 이어진다
    if (!on) return; if (Math.abs(scrollY - seen) > 1) return stop(); // 다른 것이 페이지를 옮겼다(문서 이동, 링크)
    const dt = Math.min(50, Math.max(0, t - last)) / 1000, w = 9, off = pos - goal, j = (v + w * off) * dt, e = Math.exp(-w * dt); last = t;
    pos = goal + (off + j) * e; v = (v - w * j) * e;
    if (Math.abs(goal - pos) < 0.3 && Math.abs(v) < 8) { pos = goal; on = false; }
    // 축소해 보이는 화면에서는 브라우저가 자리를 몇 픽셀 단위로 내림한다. 그래서 놓인 자리를 다시 읽어 두고, 가는 쪽으로 1px 넘게 나아갈 때만 옮긴다
    if ((pos - seen) * Math.sign(goal - seen) >= 1) { scrollTo({ top: pos, behavior: 'instant' }); seen = scrollY; }
    if (on) requestAnimationFrame(step);
  };
  // 목차나 검색 결과처럼 따로 스크롤되는 칸 위에서는 그 칸이 움직인다. 시연 화면 안은 페이지를 움직인다
  const inner = (n) => { if (n.closest?.('.app')) return false; for (; n && n !== document.body && n !== document.documentElement; n = n.parentElement) if (n.scrollHeight > n.clientHeight + 1 && /auto|scroll/.test(getComputedStyle(n).overflowY)) return true; return false; };
  addEventListener('wheel', (e) => {
    if (document.querySelector('dialog[open]')) return stop();
    if (e.ctrlKey || e.defaultPrevented || Math.abs(e.deltaX) > Math.abs(e.deltaY) || inner(e.target)) return; e.preventDefault();
    const d = e.deltaY * (e.deltaMode === 1 ? 32 : e.deltaMode === 2 ? innerHeight : 1);
    if (!on) { v = 0; pos = goal = seen = scrollY; last = performance.now(); on = true; requestAnimationFrame(step); }
    goal = Math.max(0, Math.min(document.documentElement.scrollHeight - innerHeight, goal + Math.max(-140, Math.min(140, d))));
  }, { passive: false });
  ['pointerdown', 'keydown', 'touchstart'].forEach((n) => addEventListener(n, stop, { passive: true }));
})();
