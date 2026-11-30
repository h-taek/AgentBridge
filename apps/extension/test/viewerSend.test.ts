import { strict as assert } from 'assert';
import { queueSend } from '../src/views/viewerSend';

describe('viewerSend.queueSend', () => {
  it('같은 세션의 전송은 겹치지 않는다', async () => {
    const marks: string[] = [];
    const a = queueSend('s1', () => { marks.push('a'); return true; }, 40);
    const b = queueSend('s1', () => { marks.push('b'); return true; }, 40);
    const started = Date.now();
    assert.deepEqual(await Promise.all([a, b]), [true, true]);
    assert.deepEqual(marks, ['a', 'b']);
    assert.ok(Date.now() - started >= 40);
  });

  it('다른 세션은 서로 기다리지 않는다', async () => {
    const started = Date.now();
    await Promise.all([
      queueSend('x', () => true, 200),
      queueSend('y', () => true, 200),
    ]);
    assert.ok(Date.now() - started < 200);
  });

  it('전송 실패를 그대로 돌려준다', async () => {
    assert.equal(await queueSend('s2', () => false, 10), false);
  });

  it('앞의 전송이 실패해도 뒤가 돈다', async () => {
    const results = await Promise.all([
      queueSend('s3', () => false, 10),
      queueSend('s3', () => true, 10),
    ]);
    assert.deepEqual(results, [false, true]);
  });

  it('비동기 보내기의 결과를 기다려 돌려주고, 끝난 뒤에 다음 차례가 돈다', async () => {
    const marks: string[] = [];
    const a = queueSend('s5', async () => {
      await new Promise((r) => setTimeout(r, 30));
      marks.push('a');
      return false; // 승인 대기 등으로 안 보냄
    }, 10);
    const b = queueSend('s5', () => { marks.push('b'); return true; }, 10);
    assert.deepEqual(await Promise.all([a, b]), [false, true]);
    assert.deepEqual(marks, ['a', 'b']);
  });

  it('비동기 보내기가 거부돼도 줄이 막히지 않는다', async () => {
    await assert.rejects(queueSend('s6', async () => { throw new Error('죽었다'); }, 10));
    assert.equal(await queueSend('s6', () => true, 10), true);
  });

  it('보내는 쪽이 던져도 줄이 막히지 않는다', async () => {
    const bad = queueSend('s4', () => { throw new Error('죽었다'); }, 10);
    await assert.rejects(bad);
    assert.equal(await queueSend('s4', () => true, 10), true);
  });
});
