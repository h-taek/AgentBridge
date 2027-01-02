import { describe, it } from 'node:test';
import { strict as assert } from 'node:assert';
import {
  attachWindowsClipboard, createInputRules, createTermQueue, layoutToPty, partsOf, sendInParts, SHIFT_ENTER, type InputClock,
} from '../src/terminal/index.ts';

function clock() {
  let t = 1000;
  const timers: { at: number; fn: () => void; live: boolean }[] = [];
  const c: InputClock = {
    now: () => t,
    setTimeout: (fn, ms) => {
      const h = { at: t + ms, fn, live: true };
      timers.push(h);
      return h;
    },
    clearTimeout: (h) => {
      (h as { live: boolean }).live = false;
    },
  };
  const advance = (ms: number) => {
    t += ms;
    for (const h of timers) if (h.live && h.at <= t) {
      h.live = false;
      h.fn();
    }
  };
  return { c, advance };
}

const key = (k: string, shiftKey: boolean) => ({ type: 'keydown', key: k, shiftKey, preventDefault: () => undefined });

describe('터미널 입력 규칙', () => {
  // 잡는 결함: Shift+Enter가 xterm의 그냥 Enter(CR)로 나가 하니스가 줄바꿈 대신 제출한다.
  it('Shift+Enter는 xterm에 넘기지 않고 ESC CR을 보낸다. 다른 키는 xterm이 처리한다', () => {
    const sent: string[] = [];
    const { c } = clock();
    const r = createInputRules((d) => sent.push(d), c);
    assert.equal(r.onKey(key('Enter', true)), false);
    assert.equal(r.onKey(key('Enter', false)), true);
    assert.equal(r.onKey(key('a', true)), true);
    assert.deepEqual(sent, [SHIFT_ENTER]);
  });

  // 잡는 결함: 한글 조합 중 Shift+Enter를 바로 보내 줄바꿈이 조합 글자보다 먼저 나가 글자가 다음 줄로 밀리거나,
  // IME가 한 번에 두 번 낸 keydown으로 줄바꿈이 두 번 들어가거나, 조합 확정이 오지 않아 줄바꿈이 사라진다.
  it('조합 중 Shift+Enter는 조합 글자가 나간 직후에 보내고, 50ms 안 두 번째는 버리며, 확정이 없으면 200ms 뒤 보낸다', () => {
    const sent: string[] = [];
    const { c, advance } = clock();
    const r = createInputRules((d) => sent.push(d), c);
    r.compositionStart();
    r.onKey(key('Enter', true));
    advance(10);
    r.onKey(key('Enter', true));
    assert.deepEqual(sent, []);
    r.compositionEnd();
    r.onData('한');
    assert.deepEqual(sent, ['한', SHIFT_ENTER]);
    advance(500);
    assert.deepEqual(sent, ['한', SHIFT_ENTER]);

    r.compositionStart();
    r.onKey(key('Enter', true));
    advance(199);
    assert.deepEqual(sent, ['한', SHIFT_ENTER]);
    advance(1);
    assert.deepEqual(sent, ['한', SHIFT_ENTER, SHIFT_ENTER]);
  });
});

describe('Windows 터미널 클립보드', () => {
  function setup(clipboardText: string, selection = '', vscode = false) {
    const actions: [string, string | boolean][] = [];
    const rules = attachWindowsClipboard(
      {
        element: undefined,
        getSelection: () => selection,
        clearSelection: () => { selection = ''; },
        focus: () => {},
        paste: (text) => actions.push(['붙여넣기', text]),
        input: (data, user) => actions.push([data, user]),
      },
      () => ({
        readText: async () => clipboardText,
        writeText: async (text) => { actions.push(['복사', text]); },
      }),
      { vscode },
    );
    function press(key: string, shiftKey = false) {
      const event = Object.assign(new Event('keydown', { cancelable: true }), {
        key, shiftKey, ctrlKey: true, altKey: false, metaKey: false,
      }) as KeyboardEvent;
      return [rules.onKey(event), event.defaultPrevented];
    }
    return { actions, press, forwardedCopy: () => actions.push(['복사', selection]) };
  }

  it('Ctrl+C는 선택을 복사하고 푼다. 선택이 없으면 xterm에 넘긴다', () => {
    const { actions, press } = setup('', '선택한 글');
    assert.deepEqual(press('c'), [false, true]);
    assert.deepEqual(actions, [['복사', '선택한 글']]);
    assert.deepEqual(press('c'), [true, false]);
    const vscode = setup('', '선택한 글', true);
    assert.equal(vscode.press('c')[0], false);
    vscode.forwardedCopy();
    assert.deepEqual(vscode.actions, [['복사', '선택한 글']]);
  });

  it('텍스트가 있으면 Ctrl+V와 Ctrl+Shift+V 모두 xterm 붙여넣기를 한 번씩 호출한다', async () => {
    const { actions, press } = setup('첫 줄\n둘째 줄');
    assert.deepEqual(press('v'), [false, true]);
    assert.deepEqual(press('V', true), [false, true]);
    await Promise.resolve();
    assert.deepEqual(actions, [['붙여넣기', '첫 줄\n둘째 줄'], ['붙여넣기', '첫 줄\n둘째 줄']]);
  });

  it('텍스트가 없으면 Ctrl+V만 CLI에 사용자 입력으로 보낸다', async () => {
    const { actions, press } = setup('');
    assert.deepEqual(press('v'), [false, true]);
    assert.deepEqual(press('V', true), [false, true]);
    await Promise.resolve();
    assert.deepEqual(actions, [['\x16', true]]);
    const vscode = setup('', '', true);
    vscode.press('v');
    vscode.press('V', true);
    await Promise.resolve();
    assert.deepEqual(vscode.actions, [['\x16', true]]);
  });

  it('VS Code가 붙여넣기 이벤트를 돌려보내면 텍스트가 한 번만 들어간다', async () => {
    const element = new EventTarget();
    const pasted: string[] = [];
    element.addEventListener('paste', () => pasted.push('첫 줄\n둘째 줄'));
    const rules = attachWindowsClipboard({
      element: element as HTMLElement,
      getSelection: () => '', clearSelection: () => {}, focus: () => {},
      paste: (text) => pasted.push(text), input: () => {},
    }, () => ({ readText: async () => '첫 줄\n둘째 줄', writeText: async () => {} }), { vscode: true });
    const event = Object.assign(new Event('keydown', { cancelable: true }), {
      key: 'v', shiftKey: false, ctrlKey: true, altKey: false, metaKey: false,
    }) as KeyboardEvent;
    rules.onKey(event);
    element.dispatchEvent(new Event('paste'));
    await Promise.resolve();
    assert.deepEqual(pasted, ['첫 줄\n둘째 줄']);
    const shifted = Object.assign(new Event('keydown', { cancelable: true }), {
      key: 'V', shiftKey: true, ctrlKey: true, altKey: false, metaKey: false,
    }) as KeyboardEvent;
    rules.onKey(shifted);
    await Promise.resolve();
    assert.deepEqual(pasted, ['첫 줄\n둘째 줄', '첫 줄\n둘째 줄']);
    rules.dispose();
  });
});

// 익스텐션 chatPanel.test.ts '웹뷰 xterm 쓰기 줄'과 같은 기대값이다.
describe('xterm 쓰기 줄', () => {
  const withTimers = () => {
    const timers: { ms: number; fire(): void }[] = [];
    const setTimeout = (fire: () => void, ms: number) => timers.push({ ms, fire });
    return { timers, setTimeout };
  };
  const brokenTerm = {
    write: () => {
      throw new Error('write data discarded');
    },
  };

  it('reset·크기 바꾸기는 앞서 넣은 출력이 다 해석된 뒤에 돌고, 뒤 출력은 그 다음에 넣는다', () => {
    const log: string[] = [];
    const done: (() => void)[] = [];
    const q = createTermQueue({
      write: (data, cb) => {
        log.push(`write ${String(data)}`);
        done.push(cb);
      },
    });
    q.write('old');
    q.sync(() => log.push('reset·resize'));
    q.write('snapshot');
    assert.deepEqual(log, ['write old']);
    done.shift()!();
    assert.deepEqual(log, ['write old', 'reset·resize', 'write snapshot']);
  });

  it('xterm이 write를 거절하면 줄을 되돌리고 새 snapshot을 청한다 — 뒤 크기 바꾸기가 멈추지 않게', () => {
    const log: string[] = [];
    let redraw = 0;
    const q = createTermQueue(brokenTerm, () => (redraw += 1));
    q.write('flood');
    q.sync(() => log.push('resize'));
    assert.equal(redraw, 1);
    assert.deepEqual(log, ['resize']);
  });

  it('쓰기가 실패한 뒤 온 snapshot의 reset은 실패 전에 xterm에 넘긴 쓰기의 해석이 끝난 뒤에 돈다', () => {
    const log: string[] = [];
    const done: (() => void)[] = [];
    const q = createTermQueue(
      {
        write: (data, cb) => {
          if (data === 'boom') throw new Error('write data discarded');
          log.push(`write ${String(data)}`);
          done.push(cb);
        },
      },
      () => log.push('redraw'),
    );
    q.write('old');
    q.write('boom');
    q.snapshotArrived();
    q.sync(() => log.push('reset'));
    assert.deepEqual(log, ['write old', 'redraw']);
    done.shift()!();
    assert.deepEqual(log, ['write old', 'redraw', 'reset']);
  });

  it('새 snapshot을 받기 전 실패가 거듭돼도 redraw는 한 번만 청한다', () => {
    const { timers, setTimeout } = withTimers();
    let redraw = 0;
    const q = createTermQueue(brokenTerm, () => (redraw += 1), { redrawDelayMs: 5, setTimeout });
    q.write('a');
    q.write('b');
    timers.forEach((t) => t.fire());
    assert.equal(redraw, 1);
  });

  it('복구가 연달아 실패하면 간격을 두 배씩 늘려 상한까지 가고, 상한 뒤에도 그 간격으로 계속 청한다', () => {
    const { timers, setTimeout } = withTimers();
    let redraw = 0;
    const q = createTermQueue(brokenTerm, () => (redraw += 1), { redrawDelayMs: 10, maxRedrawDelayMs: 40, setTimeout });
    q.write('x');
    assert.equal(redraw, 1);
    for (let i = 0; i < 5; i++) {
      q.snapshotArrived();
      q.write('x');
      timers[i].fire();
    }
    assert.deepEqual(timers.map((t) => t.ms), [10, 20, 40, 40, 40]);
    assert.equal(redraw, 6);
  });

  it('복구된 snapshot(실패 없이 끝난 것) 뒤에는 간격을 처음부터 센다', () => {
    const { timers, setTimeout } = withTimers();
    let redraw = 0;
    const q = createTermQueue(brokenTerm, () => (redraw += 1), { redrawDelayMs: 10, maxRedrawDelayMs: 40, setTimeout });
    q.write('x');
    q.snapshotArrived();
    q.write('x');
    assert.equal(timers.length, 1);
    timers[0].fire();
    assert.equal(redraw, 2);
    q.snapshotArrived();
    q.recovered();
    q.write('x');
    assert.equal(redraw, 3);
    assert.equal(timers.length, 1);
  });

  it('snapshot의 reset·크기 바꾸기가 실패했으면 그 snapshot은 복구로 세지 않는다', () => {
    const { timers, setTimeout } = withTimers();
    let redraw = 0;
    const q = createTermQueue({ write: (_d, cb) => cb() }, () => (redraw += 1), {
      redrawDelayMs: 10,
      maxRedrawDelayMs: 40,
      setTimeout,
    });
    const snapshot = () => {
      q.snapshotArrived();
      q.sync(() => {
        throw new Error('reset 실패');
      });
      q.write('snap');
      q.sync(() => q.recovered());
    };
    snapshot();
    assert.equal(redraw, 1);
    snapshot();
    assert.equal(redraw, 1);
    assert.equal(timers.length, 1);
  });

  it('해석 중인 출력이 상한을 넘으면 다음 출력은 앞 출력의 해석이 끝난 뒤에 넘긴다', () => {
    const log: string[] = [];
    const done: (() => void)[] = [];
    const q = createTermQueue(
      {
        write: (data, cb) => {
          log.push(String(data));
          done.push(cb);
        },
      },
      () => undefined,
      { maxParsing: 4 },
    );
    q.write('abcd');
    q.write('e');
    assert.deepEqual(log, ['abcd']);
    done.shift()!();
    assert.deepEqual(log, ['abcd', 'e']);
  });
  // 잡는 결함: snapshot의 reset·크기 바꾸기나 쓰기가 실패해 대기열을 비운 뒤에도, 그 뒤에 넣은 '적용 끝' 표시가 돌아 그리지 못한
  // 화면에서 입력이 풀린다.
  it('snapshot은 reset·크기·쓰기를 한 작업으로 하고 다 성공했을 때만 done을 부르며, 실패하면 다시 그리기를 청한다', () => {
    const log: string[] = [];
    let redraw = 0;
    const throwing = {
      write: () => {
        throw new Error('write data discarded');
      },
    };
    const q1 = createTermQueue(throwing, () => (redraw += 1));
    q1.snapshot(() => log.push('reset'), 'snap', () => log.push('done'));
    assert.deepEqual(log, ['reset']);
    assert.equal(redraw, 1);

    const q2 = createTermQueue({ write: (_d, cb) => cb() }, () => (redraw += 1));
    q2.snapshot(
      () => {
        throw new Error('reset 실패');
      },
      'snap',
      () => log.push('done'),
    );
    q2.write('after');
    assert.deepEqual(log, ['reset']);
    assert.equal(redraw, 2);

    const q3 = createTermQueue({ write: (_d, cb) => cb() });
    q3.snapshot(() => log.push('reset'), 'snap', () => log.push('done'));
    assert.deepEqual(log, ['reset', 'reset', 'done']);
  });
});

describe('PTY 크기로 그리기', () => {
  // 글자 크기 1pt당 칸 너비 0.6px·높이 1.2px로 재는 가짜 xterm과 fit 애드온. 창은 780×468px — 기본 13pt로 100×30칸.
  function fake(width: number) {
    const term = {
      cols: 0,
      rows: 0,
      options: { fontSize: 13 } as { fontSize?: number },
      resize(c: number, r: number) {
        term.cols = c;
        term.rows = r;
      },
    };
    const fit = {
      proposeDimensions: () => {
        const f = term.options.fontSize ?? 13;
        return { cols: Math.floor(width / (f * 0.6)), rows: Math.floor(468 / (f * 1.2)) };
      },
    };
    return { term, fit };
  }

  // 잡는 결함: 크기 주인인 화면의 칸이 좁아지면, 새 크기가 core를 거쳐 PTY에 닿을 때까지 옛 PTY 크기에 맞춰 글자를
  // 줄였다가 되돌린다(탭 크기를 바꿀 때마다 깜박임). 반대로 주인이 아닌 화면이 실제 PTY와 다른 자기 창 크기로 그린다.
  // 기대값 출처: spec/03 7.3절(PTY 크기로 그리되, 주인이면 창이 바뀌는 즉시 창 크기로), 칸 수는 손으로 구한 값.
  it('주인이면 좁아진 창 크기로 바로 그리고, 주인이 아니면 PTY 크기에 맞춰 글자를 줄인다', () => {
    const pty = { cols: 100, rows: 30 };
    const own = fake(468); // 창이 60칸으로 좁아졌다
    assert.deepEqual(layoutToPty(own.term, own.fit, 13, pty, true), { cols: 60, rows: 30 });
    assert.deepEqual([own.term.cols, own.term.rows, own.term.options.fontSize], [60, 30, 13]);

    const other = fake(468);
    assert.deepEqual(layoutToPty(other.term, other.fit, 13, pty, false), { cols: 60, rows: 30 });
    assert.deepEqual([other.term.cols, other.term.rows], [100, 30]);
    assert.ok((other.term.options.fontSize ?? 13) < 13, '주인이 아니면 PTY 전체가 들게 글자를 줄인다');
  });

  // 잡는 결함: 설정 화면 등에 가려진 터미널을 다시 맞출 때 최소 크기로 줄여, 돌아오면 커서가 있던 줄만 남는다.
  // 기대값 출처: baseFit의 계약(가려져 잴 수 없으면 null, 크기를 바꾸지 않는다). 2칸 1줄은 FitAddon이 가려진 자리에 주는 값.
  it('가려진 터미널은 크기를 바꾸지 않는다', () => {
    const { term } = fake(780);
    term.resize(100, 30);
    const hidden = { ...term, element: { parentElement: { clientWidth: 0, clientHeight: 0 } } as HTMLElement };
    hidden.resize = (c, r) => void Object.assign(hidden, { cols: c, rows: r });
    const fit = { proposeDimensions: () => ({ cols: 2, rows: 1 }) };
    assert.equal(layoutToPty(hidden, fit, 13, { cols: 100, rows: 30 }, true), null);
    assert.deepEqual([hidden.cols, hidden.rows], [100, 30]);
  });
});

describe('첨부 조각 전송', () => {
  // 잡는 결함: 조각 크기로 딱 나누어떨어지는 파일에 마지막 표시가 없는 빈 조각을 더 보내거나 마지막 표시를 빠뜨려 core가 제자리에
  // 두지 않는다. 빈 파일은 아무것도 보내지 않아 경로를 못 받는다. 조각마다 업로드 id가 달라 core가 이어 붙이지 못한다.
  // 기대값 출처: spec/03 5.4절 첨부(조각 전송), 구간은 손으로 구한 값.
  it('구간을 빠짐없이 차례로 같은 id로 보내고 마지막 조각에만 last를 붙인다', async () => {
    const run = async (size: number) => {
      const sent: string[] = [];
      const path = await sendInParts(
        partsOf(size, async (o, l) => `${o}+${l}`, 4),
        async (p) => (sent.push(`${p.dataBase64}${p.upload.last ? '!' : ''}@${p.upload.id}`), '/saved'),
        'u',
      );
      return { path, sent };
    };
    assert.deepEqual(await run(8), { path: '/saved', sent: ['0+4@u', '4+4!@u'] });
    assert.deepEqual((await run(9)).sent, ['0+4@u', '4+4@u', '8+1!@u']);
    assert.deepEqual((await run(0)).sent, ['0+0!@u']);
  });
});
