// 일을 나눠 맡기는 에이전트: 앱 전체를 그린 큰 창 둘과 서브 터미널 셋. 창 폭이 휴대폰 경계를 넘으면 돌려준 함수로 다시 그린다
function startWeave() {
  const one = (h, run) => ({ html: () => crop('', term('t', h)), run }), sub = (h, ask, work) => ({ html: () => crop('', term('t', h, 'harbor', false)), async run(s) { s.line('#t', `${MARK[h]} ${ask}`, 'you'); s.busy('#t'); await s.wait(700); await work(s); } });
  // 카메라: 앱 전체를 그려 두고 필요한 곳으로 다가갔다 물러난다
  class Cam extends Stage {
    api(me) {
      const s = super.api(me), root = this.el;
      s.cam = async (sel, z = 9, ms = 1100) => {
        if (SMALL) return; const sh = s.q('.shell'), W = root.offsetWidth, H = root.offsetHeight, hold = (v, lo) => Math.min(0, Math.max(lo, v)); let q = 1, x = 0, y = 0;
        if (sel) { const r = s.q(sel).getBoundingClientRect(), o = sh.getBoundingClientRect(), k = o.width / W; q = Math.min(z, W / (r.width / k)); x = hold(W / 2 - ((r.left - o.left + r.width / 2) / k) * q, W - W * q); y = hold(H / 2 - ((r.top - o.top + r.height / 2) / k) * q, H - H * q); }
        sh.style.transition = ms ? `transform ${ms}ms cubic-bezier(.6, .02, .2, 1)` : 'none'; sh.style.transform = `translate(${x}px, ${y}px) scale(${q})`; if (ms) await s.wait(ms + 150);
      };
      // 왼쪽 목록에서 고른 세션을 같은 칸의 탭으로 연다
      s.show = (rowId, id, tabs) => { s.root.querySelectorAll('.row.sel').forEach((r) => r.classList.remove('sel')); s.q(`#${rowId}`)?.classList.add('sel'); s.q('#gbar').innerHTML = bar(...tabs); s.root.querySelectorAll('#g > .tt').forEach((t) => { t.style.display = t.id === id ? '' : 'none'; }); roll(s.q(`#${id}`)); };
      s.open = async (rowId) => { if (!SMALL) { await s.click(`#${rowId}`); s.hide(); } };
      s.child = (i, h, n) => { if (!SMALL) s.put('#slot', row(i, h, 'running', n, T.now, 'child')); };
      s.pane = (id, h, ask) => { const t = document.createElement('template'); t.innerHTML = term(id, h, 'harbor', false); t.content.firstElementChild.style.display = 'none'; s.q('#g').append(t.content.firstElementChild); s.line(`#${id}`, `${MARK[h]} ${ask}`, 'you'); s.busy(`#${id}`); };
      // 대화 칸을 창과 같은 비율로 맞춘다. 다가갔을 때 탭바가 창 위에, 칸의 끝이 창 아래에 꼭 닿는다
      const cell = root.querySelector('.stage .split.column > .cell'); if (cell) cell.style.flex = `0 0 ${(cell.offsetWidth * root.offsetHeight) / root.offsetWidth}px`;
      s.cam('.stage .group', 9, 0); return s;
    }
  }
  const shell = `<div class="tt"><div class="log"><div><span class="ok">➜</span> <span class="cb">harbor</span> pnpm dev</div><div><b>VITE</b> <span class="dimm">ready in 312 ms</span></div><div><span class="ok">➜</span> Local: <span class="cb">http://localhost:5173/</span></div></div></div>`;
  const whole = (name) => app(side(projects(row('a', 'claude', 'running', name, T.now, 'sel') + '<div id="slot"></div>' + row('c', 'codex', 'idle', T.refund, T.h(1)))), WT, stage(SMALL ? group('g', bar([dot('claude', 'running'), name, 1]), term('t', 'claude')) : `<div class="split column"><div class="cell" style="flex-grow:3">${group('g', bar([dot('claude', 'running'), name, 1]), term('t', 'claude'))}</div><div class="gl"></div><div class="cell" style="flex-grow:1">${group('sh', bar([icon('term', 14), 'pnpm dev', 1]), shell, false)}</div></div>`));
  const start = (h, t, m = '') => `ergane agent start --harness ${h}${m && ` --model ${m}`} --isolate --title "${t}" …`;
  const FARE = L('booking fares', '예매 요금'), SEAT = L('seat selection', '좌석 선택');
  const SUBS = { html: () => whole(FARE), async run(s) {
    const n1 = L('01 fare rules', '01 요금 규칙'), n2 = L('02 booking API', '02 예매 API'), n3 = L('03 booking screen', '03 예매 화면'), me = (a, on) => [dot('claude', a), FARE, on];
    await s.ask('#t', L('Fix fares across booking. Split it three ways and hand it to subagents.', '예매 요금 전체를 손보자. 셋으로 나눠서 서브에이전트로 돌려'));
    const d = s.line('#t', did('claude', 'Bash', start('claude', n1), '', true)); await s.wait(700); await s.cam(null);
    d.innerHTML = did('claude', 'Bash', start('claude', n1), 'golden-gate'); s.child('x', 'claude', n1); await s.wait(900);
    await s.tool('#t', 'Bash', start('codex', n2), 'tower-bridge', 500); s.child('y', 'codex', n2); await s.wait(600);
    await s.tool('#t', 'Bash', start('agy', n3), 'rialto', 500); s.child('z', 'agy', n3); await s.wait(400);
    s.pane('t2', 'codex', L('Return the fare breakdown from the API.', 'API가 요금 내역도 돌려주게 해.'));
    await s.cam('.side .list', 1.75); await s.wait(700); await s.open('y');
    s.show('y', 't2', [me('running', 0), [dot('codex', 'running'), n2, 1]]); await s.cam('.stage .group');
    await s.tool('#t2', 'Read', 'src/api/bookings.ts', '', 600); await s.tool('#t2', 'Edited', 'src/api/bookings.ts (+18 -3)', '', 1000); s.state('#x', 'done'); await s.tool('#t2', 'Bash', 'pnpm test api', '22 passed', 1000);
    await s.say('#t2', L('The response now includes the fare breakdown.', '응답에 요금 내역을 넣었습니다.'), 1300); s.idle('#t2');
    await s.cam(null); s.state('#y', 'done'); await s.wait(500); s.state('#z', 'done'); await s.wait(500); await s.open('a');
    s.show('a', 't', [me('running', 1), [dot('codex', 'done'), n2, 0]]); await s.cam('.stage .group');
    await s.tool('#t', 'Bash', 'ergane agent read golden-gate tower-bridge rialto', L('… +41 lines', '… +41 lines'), 800);
    await s.say('#t', L('All three are done. Fares, API and screen agree on the same total.', '셋 다 끝났습니다. 요금 규칙, API, 화면의 합계가 모두 같습니다.'), 2600); s.state('#a', 'done');
  } };
  const ORCH = { html: () => whole(SEAT), async run(s) {
    const n1 = L('01 seat inventory', '01 좌석 재고'), n2 = L('02 seat map', '02 좌석 배치도'), n3 = L('03 review', '03 검토'), me = (a, on) => [dot('claude', a), SEAT, on];
    await s.ask('#t', L('/ergane-orchestration Build plan.md.', '/ergane-orchestration plan.md 구현 진행해')); await s.tool('#t', 'Read', 'plan.md', '', 500);
    await s.tool('#t', 'Bash', 'ergane agent models', 'gpt-6.1-terra standard<br>gemini-4-hydrogen light<br>claude-sonnet-5-6 standard', 800);
    await s.say('#t', L('Inventory goes to Codex, the map to Antigravity. Another model will review both.', '재고는 Codex, 배치도는 Antigravity에 맡기고, 검토는 다른 모델이 합니다.'), 1300);
    const d = s.line('#t', did('claude', 'Bash', start('codex', n1, 'gpt-6.1-terra'), '', true)); await s.wait(400); await s.cam(null);
    d.innerHTML = did('claude', 'Bash', start('codex', n1, 'gpt-6.1-terra'), 'golden-gate'); s.child('x', 'codex', n1); await s.wait(700);
    await s.tool('#t', 'Bash', start('agy', n2, 'gemini-4-hydrogen'), 'tower-bridge', 500); s.child('y', 'agy', n2); await s.wait(1500); s.state('#y', 'done'); await s.wait(500); s.state('#x', 'done'); await s.wait(400);
    await s.tool('#t', 'Bash', `ergane agent start --harness claude --model claude-sonnet-5-6 --title "${n3}" …`, 'forth-bridge', 500); s.child('z', 'claude', n3); s.pane('t2', 'claude', L('Review the seat inventory and the seat map against plan.md.', 'plan.md 기준으로 좌석 재고와 배치도를 검토해.'));
    await s.cam('.side .list', 1.75); await s.wait(500); await s.open('z');
    s.show('z', 't2', [me('running', 0), [dot('claude', 'running'), n3, 1]]); await s.cam('.stage .group');
    await s.tool('#t2', 'Read', 'src/booking/hold.ts', '', 900); await s.tool('#t2', 'Bash', 'pnpm test seats', '18 passed', 900);
    await s.say('#t2', L('One bug: a held seat is never released. hold.ts has no time limit.', '버그가 하나 있습니다. 잡아 둔 좌석이 풀리지 않습니다. hold.ts에 제한 시간이 없습니다.'), 2000); s.idle('#t2');
    await s.cam(null); s.state('#z', 'done'); await s.open('a'); s.show('a', 't', [me('running', 1), [dot('claude', 'done'), n3, 0]]);
    await s.tool('#t', 'Bash', L('ergane agent send golden-gate "Release held seats after 10 minutes" …', 'ergane agent send golden-gate "잡아 둔 좌석을 10분 뒤에 풀어" …'), '', 400); s.state('#x', 'running'); await s.cam('.side .list', 1.75); await s.wait(1100); s.state('#x', 'done'); await s.wait(500);
    await s.tool('#t', 'Bash', L('ergane agent send forth-bridge "Review the fix" …', 'ergane agent send forth-bridge "수정한 곳을 다시 검토해" …'), '', 400); s.state('#z', 'running'); await s.wait(1200); s.state('#z', 'done'); await s.wait(500); await s.cam('.stage .group');
    await s.tool('#t', 'Bash', 'ergane agent merge golden-gate', 'src/booking/hold.ts', 450); await s.tool('#t', 'Bash', 'ergane agent merge tower-bridge', 'src/book/SeatMap.tsx', 450);
    await s.say('#t', L('The fix passed the second review, and both parts are merged. Nothing is committed yet.', '수정분이 재검토를 통과해 둘 다 합쳤습니다. 아직 커밋하지는 않았습니다.'), 2600); s.state('#a', 'done');
  } };
  const W3 = [
    SUBS,
    sub('claude', L('Apply the child discount per leg.', '어린이 할인을 편마다 적용해.'), async (s) => { await s.tool('#t', 'Update', 'src/booking/fares.ts', L('Added 6 lines, removed 2 lines', 'Added 6 lines, removed 2 lines'), 1100); await s.tool('#t', 'Bash', 'pnpm test fares', '14 passed', 1300); await s.say('#t', L('Every leg now gets the discount.', '모든 편에 할인이 적용됩니다.'), 2600); }),
    sub('codex', L('Return the fare breakdown from the API.', 'API가 요금 내역도 돌려주게 해.'), async (s) => { await s.wait(500); await s.tool('#t', 'Edited', 'src/api/bookings.ts', '', 1300); await s.tool('#t', 'Bash', 'pnpm test api', '22 passed', 1200); await s.say('#t', L('The breakdown is in the response.', '응답에 요금 내역을 넣었습니다.'), 2600); }),
    sub('agy', L('Show the discount on the booking page.', '예매 화면에 할인 금액을 보여 줘.'), async (s) => { await s.wait(900); await s.tool('#t', 'Edit', 'src/book/Summary.tsx', '', 1200); await s.tool('#t', 'Bash', 'pnpm build', L('built in 2.1s', 'built in 2.1s'), 1100); await s.say('#t', L('The summary shows the discount.', '요약에 할인 금액이 보입니다.'), 2600); }),
    ORCH,
  ];
  const draw = () => [...document.querySelectorAll('.wv-stage')].map((el, i) => {
    const big = i % 4 === 0; fit(el, big ? (SMALL ? 480 : 1000) : 440, big ? 0.6 : 0.62);
    if (el.stage) { const on = !el.stage.done; el.stage.stop(); if (on) el.stage.start(); return; }
    const s = (el.stage = new (big ? Cam : Stage)(el, W3[i])); watch(el.parentElement, () => s.start(), () => s.stop());
  });
  draw(); return draw;
}
