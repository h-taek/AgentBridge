import { strict as assert } from 'assert';
import {
  extractSessionIdFromStdin,
  extractInvocationNum,
} from '@agentbridge/core';

// 훅 입력 읽기. 소비자는 헬퍼(bin/agentbridge-memory.js) 하나다. 훅은 프롬프트를 읽지 않는다(0.11.0 spec/01).
describe('globalInject — extractSessionIdFromStdin', () => {
  it('agy conversationId를 뽑는다 (폴백 conversation_id)', () => {
    assert.equal(extractSessionIdFromStdin(JSON.stringify({ conversationId: 'a1' }), 'agy'), 'a1');
    assert.equal(extractSessionIdFromStdin(JSON.stringify({ conversation_id: 'a2' }), 'agy'), 'a2');
  });
  it('codex session_id를 뽑는다', () => {
    assert.equal(extractSessionIdFromStdin(JSON.stringify({ session_id: 'c1' }), 'codex'), 'c1');
  });
  it('claude/알 수 없는 agent는 대상 아님 → 빈 문자열', () => {
    assert.equal(extractSessionIdFromStdin(JSON.stringify({ session_id: 'x' }), 'claude'), '');
  });
  it('JSON이 아니거나 필드가 없으면 빈 문자열', () => {
    assert.equal(extractSessionIdFromStdin('not json', 'codex'), '');
    assert.equal(extractSessionIdFromStdin(JSON.stringify({ other: 'q' }), 'agy'), '');
    assert.equal(extractSessionIdFromStdin('', 'codex'), '');
  });
});

describe('globalInject — extractInvocationNum', () => {
  it('agy PreInvocation의 invocationNum을 뽑는다', () => {
    assert.equal(extractInvocationNum(JSON.stringify({ invocationNum: 0 })), 0);
    assert.equal(extractInvocationNum(JSON.stringify({ invocationNum: 3 })), 3);
  });
  it('필드가 없거나 숫자가 아니면 null — 게이트를 못 걸면 막지 않는다', () => {
    assert.equal(extractInvocationNum(JSON.stringify({ other: 1 })), null);
    assert.equal(extractInvocationNum(JSON.stringify({ invocationNum: 'x' })), null);
    assert.equal(extractInvocationNum('not json'), null);
  });
});
