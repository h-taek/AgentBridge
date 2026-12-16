// 세션 탭을 닫을 때 확인 창을 띄울지 (spec/02 2.2절).
//
// 웹뷰 탭의 닫기는 가로챌 수 없어서 닫힌 뒤에 묻고, 취소하면 다시 연다. 이 판정이 틀리면 사용자가 묻지 않은
// 자리에서 세션을 잃거나, 다른 화면이 보고 있는데도 확인 창이 떠서 확인 자체가 무시된다.
import { strict as assert } from 'assert';
import { closeNeedsPlan, decideClose } from '../src/views/closeConfirm';

const state = { shuttingDown: false, removed: false, running: true, askDisabled: false };
const working = { working: true, otherViewers: 0 };

describe('closeConfirm', () => {
  it('core가 진행 중이라 하고 다른 화면이 없으면 묻는다', () => {
    assert.equal(decideClose(state, working), 'ask');
  });

  it('진행 중이 아니면 묻지 않는다 — 60초 넘게 출력이 없는 모름도 core가 진행 중으로 치지 않는다', () => {
    assert.equal(decideClose(state, { working: false, otherViewers: 0 }), 'close');
  });

  it('다른 화면이 같은 세션을 보고 있으면 묻지 않는다 — 닫아도 세션이 끝나지 않는다', () => {
    assert.equal(decideClose(state, { working: true, otherViewers: 1 }), 'close');
  });

  it('core에 묻지 못했으면 묻지 않는다 — 판정할 수 없을 때', () => {
    assert.equal(decideClose(state, null), 'close');
  });

  it('창이 내려가는 중·세션이 지워짐·프로세스가 끝남·설정에서 끔이면 core에 묻지도 않고 닫는다', () => {
    for (const s of [
      { ...state, shuttingDown: true },
      { ...state, removed: true },
      { ...state, running: false },
      { ...state, askDisabled: true },
    ]) {
      assert.equal(closeNeedsPlan(s), false, JSON.stringify(s));
      assert.equal(decideClose(s, working), 'close', JSON.stringify(s));
    }
    assert.equal(closeNeedsPlan(state), true);
  });
});
