import { describe, it } from 'node:test'
import { strict as assert } from 'node:assert'
import { workspaceTitle } from '../src/scratchpad/index.ts'

describe('scratchpad', () => {
  // 잡는 결함: '폴더 없음' 이름이 다른 폴더(이름 앞부분만 같은 폴더 포함)에 붙거나, 사용자가 고친 제목을 덮어쓴다(spec/02 2.9절).
  it("shows the no-folder label only for the scratchpad's default title", () => {
    const sp = '/u/agentbridge/scratchpad'
    assert.equal(workspaceTitle('scratchpad', sp, sp, '폴더 없음'), '폴더 없음')
    assert.equal(workspaceTitle('질문들', sp, sp, '폴더 없음'), '질문들')
    assert.equal(workspaceTitle('scratchpad', '/u/x/scratchpad', sp, '폴더 없음'), 'scratchpad')
  })
})
