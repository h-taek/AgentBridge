// 0.5.0 6단계 후속 — 모델의 지식 쓰기가 호스트를 거친다.
//
// 파일 자체는 CLI도 쓸 수 있다. 호스트를 거치는 이유는 쓴 것이 그 자리에서 화면에 뜨게
// 하려는 것이다 — 뱃지와 목록을 쥔 쪽이 곧 쓰는 쪽이 된다.
// 봉투는 다른 프로세스에서 JSON으로 건너오므로 모양을 믿지 않고 확인한다.
import { strict as assert } from 'assert';
import { promises as fs } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import {
  parseMemoryWriteRequest,
  applyMemoryWrite,
  WriteError,
  readProposals,
  writeProfileDocs,
  getGlobalDir,
  proposalsDir,
} from '@agentbridge/core';

const addPayload = {
  op: 'add',
  scope: 'user',
  profileId: 'default',
  category: 'workflows',
  fields: { title: '제목', summary: '요약', body: '본문' },
};

describe('memory write — 봉투 확인', () => {
  it('정상 add 봉투를 통과시킨다', () => {
    const req = parseMemoryWriteRequest(addPayload);
    assert.equal(req.op, 'add');
    assert.equal(req.profileId, 'default');
    assert.equal(req.fields.title, '제목');
  });

  it('정상 update 봉투를 통과시킨다', () => {
    const req = parseMemoryWriteRequest({ ...addPayload, op: 'update', id: 'workflows/foo' });
    assert.equal(req.op, 'update');
    assert.equal(req.id, 'workflows/foo');
  });

  it('정상 withdraw 봉투를 통과시킨다', () => {
    const req = parseMemoryWriteRequest({
      op: 'withdraw',
      scope: 'user',
      profileId: 'default',
      id: 'workflows__foo__abc1234',
    });
    assert.equal(req.op, 'withdraw');
    assert.equal(req.id, 'workflows__foo__abc1234');
  });

  it('withdraw에 식별자가 없거나 경로 구분자가 있으면 거절한다', () => {
    assert.throws(
      () => parseMemoryWriteRequest({ op: 'withdraw', scope: 'user', profileId: 'default' }),
      WriteError,
    );
    assert.throws(
      () => parseMemoryWriteRequest({ op: 'withdraw', scope: 'user', profileId: 'default', id: '../evil' }),
      WriteError,
    );
  });

  it('모르는 종류는 거절한다', () => {
    assert.throws(() => parseMemoryWriteRequest({ ...addPayload, op: 'delete' }), WriteError);
  });

  it('봉투가 아예 아니면 거절한다', () => {
    assert.throws(() => parseMemoryWriteRequest(null), WriteError);
    assert.throws(() => parseMemoryWriteRequest('add'), WriteError);
  });

  it('프로필이나 범위가 없으면 거절한다', () => {
    assert.throws(() => parseMemoryWriteRequest({ ...addPayload, profileId: '' }), WriteError);
    assert.throws(() => parseMemoryWriteRequest({ ...addPayload, scope: 'team' }), WriteError);
  });

  it('update에 식별자가 없으면 거절한다', () => {
    assert.throws(() => parseMemoryWriteRequest({ ...addPayload, op: 'update' }), WriteError);
  });
});

describe('memory write — 호스트가 실제로 쓴다', () => {
  let storageRoot: string;

  beforeEach(async () => {
    storageRoot = await fs.mkdtemp(join(tmpdir(), 'agentbridge-memwrite-'));
  });

  afterEach(async () => {
    await fs.rm(storageRoot, { recursive: true, force: true });
  });

  it('add가 제안 큐에 들어간다', async () => {
    const out = await applyMemoryWrite(storageRoot, parseMemoryWriteRequest(addPayload));
    assert.match(out, /제안 큐/);
    const queued = await readProposals(getGlobalDir(storageRoot), 'default', 'user');
    assert.equal(queued.length, 1);
    assert.equal(queued[0].title, '제목');
  });

  it('없는 항목을 고치려 하면 거절하고 큐를 안 건드린다', async () => {
    await assert.rejects(
      () => applyMemoryWrite(storageRoot, parseMemoryWriteRequest({ ...addPayload, op: 'update', id: 'workflows/none' })),
      WriteError,
    );
    const queued = await readProposals(getGlobalDir(storageRoot), 'default', 'user');
    assert.equal(queued.length, 0);
  });

  it('withdraw가 대기 제안 파일을 지우고 결과 문구를 낸다', async () => {
    await applyMemoryWrite(storageRoot, parseMemoryWriteRequest(addPayload));
    const [proposal] = await readProposals(getGlobalDir(storageRoot), 'default', 'user');
    assert.ok(proposal);

    const out = await applyMemoryWrite(
      storageRoot,
      parseMemoryWriteRequest({ op: 'withdraw', scope: 'user', profileId: 'default', id: proposal.id }),
    );
    assert.match(out, /대기 제안을 내렸다/);
    assert.ok(out.includes(proposal.id));

    const remaining = await readProposals(getGlobalDir(storageRoot), 'default', 'user');
    assert.equal(remaining.length, 0);
  });

  it('없는 제안을 withdraw하려 하면 거절한다', async () => {
    await assert.rejects(
      () => applyMemoryWrite(
        storageRoot,
        parseMemoryWriteRequest({ op: 'withdraw', scope: 'user', profileId: 'default', id: 'workflows__none__0000000' }),
      ),
      WriteError,
    );
  });

  it('대기 제안과 제목이 겹치면 withdraw 안내 문구를 낸다', async () => {
    await applyMemoryWrite(storageRoot, parseMemoryWriteRequest(addPayload));
    const [proposal] = await readProposals(getGlobalDir(storageRoot), 'default', 'user');
    assert.ok(proposal);

    const out = await applyMemoryWrite(storageRoot, parseMemoryWriteRequest(addPayload));
    assert.match(out, /대기열에 같은 제목의 제안이 있다/);
    assert.ok(out.includes(`memory withdraw ${proposal.id}`));
  });

  it('승인된 문서와 제목이 겹치면 update 안내 문구를 낸다', async () => {
    await writeProfileDocs(getGlobalDir(storageRoot), 'default', {
      docs: [{
        category: 'workflows',
        slug: 'existing-doc',
        title: '제목',
        summary: '요약',
        body: '본문',
        indexEntries: ['제목'],
      }],
    });

    const out = await applyMemoryWrite(storageRoot, parseMemoryWriteRequest(addPayload));
    assert.match(out, /memory update/);
  });

  it('같은 항목을 고치는 제안이 대기 중이면 거절하고 첫 제안 파일은 바이트 그대로 둔다', async () => {
    const globalDir = getGlobalDir(storageRoot);
    await writeProfileDocs(globalDir, 'default', {
      docs: [
        {
          category: 'workflows',
          slug: 'sub-eval',
          title: 'Sub evaluation',
          summary: '승인된 요약',
          body: '승인된 본문',
          indexEntries: ['sub evaluation'],
        },
        {
          category: 'workflows',
          slug: 'other-doc',
          title: '다른 항목',
          summary: '다른 요약',
          body: '다른 본문',
          indexEntries: ['다른 항목'],
        },
      ],
    });

    await applyMemoryWrite(
      storageRoot,
      parseMemoryWriteRequest({
        op: 'update',
        scope: 'user',
        profileId: 'default',
        id: 'workflows/sub-eval',
        fields: { summary: '첫 제안 요약', body: '첫 제안 본문 첫 줄\n둘째 줄' },
      }),
    );

    const [firstProposal] = await readProposals(globalDir, 'default', 'user');
    assert.ok(firstProposal);
    const proposalFile = join(proposalsDir(globalDir, 'default', 'user'), `${firstProposal.id}.json`);
    const beforeBytes = await fs.readFile(proposalFile);

    await assert.rejects(
      () =>
        applyMemoryWrite(
          storageRoot,
          parseMemoryWriteRequest({
            op: 'update',
            scope: 'user',
            profileId: 'default',
            id: 'workflows/sub-eval',
            fields: { body: '덮어쓰려는 둘째 본문' },
          }),
        ),
      (err: unknown) => {
        assert.ok(err instanceof WriteError);
        const lines = err.message.split('\n');
        assert.equal(lines[0], `대기 중인 제안이 있다: ${firstProposal.id}`);
        assert.ok(err.message.includes('Sub evaluation'));
        assert.ok(err.message.includes('첫 제안 요약'));
        assert.ok(err.message.includes('첫 제안 본문 첫 줄\n둘째 줄'));
        assert.ok(!err.message.includes('덮어쓰려는 둘째 본문'));
        assert.ok(lines[lines.length - 1]!.includes(`memory withdraw ${firstProposal.id}`));
        return true;
      },
    );

    const afterBytes = await fs.readFile(proposalFile);
    assert.deepEqual(afterBytes, beforeBytes);
    assert.equal((await readProposals(globalDir, 'default', 'user')).length, 1);

    const otherOut = await applyMemoryWrite(
      storageRoot,
      parseMemoryWriteRequest({
        op: 'update',
        scope: 'user',
        profileId: 'default',
        id: 'workflows/other-doc',
        fields: { body: '다른 항목 고침' },
      }),
    );
    assert.match(otherOut, /고침 제안/);
    assert.equal((await readProposals(globalDir, 'default', 'user')).length, 2);
  });

  it('첫 제안이 제목을 바꿨어도 targetSlug로 찾아 거절하고 대기 중 본문을 보여 준다', async () => {
    const globalDir = getGlobalDir(storageRoot);
    await writeProfileDocs(globalDir, 'default', {
      docs: [{
        category: 'workflows',
        slug: 'target-match',
        title: '원래 제목',
        summary: '원래 요약',
        body: '원래 본문',
        indexEntries: ['원래 제목'],
      }],
    });

    await applyMemoryWrite(
      storageRoot,
      parseMemoryWriteRequest({
        op: 'update',
        scope: 'user',
        profileId: 'default',
        id: 'workflows/target-match',
        fields: { title: '바뀐 제목', summary: '바뀐 요약', body: '대기 중인 새 본문' },
      }),
    );

    const [pending] = await readProposals(globalDir, 'default', 'user');
    assert.ok(pending);
    const proposalFile = join(proposalsDir(globalDir, 'default', 'user'), `${pending.id}.json`);
    const beforeBytes = await fs.readFile(proposalFile);

    await assert.rejects(
      () =>
        applyMemoryWrite(
          storageRoot,
          parseMemoryWriteRequest({
            op: 'update',
            scope: 'user',
            profileId: 'default',
            id: 'workflows/target-match',
            fields: { title: '또 다른 제목', body: '세 번째 본문' },
          }),
        ),
      (err: unknown) => {
        assert.ok(err instanceof WriteError);
        assert.equal(err.message.split('\n')[0], `대기 중인 제안이 있다: ${pending.id}`);
        assert.ok(err.message.includes('바뀐 제목'));
        assert.ok(err.message.includes('바뀐 요약'));
        assert.ok(err.message.includes('대기 중인 새 본문'));
        assert.ok(err.message.includes(`memory withdraw ${pending.id}`));
        return true;
      },
    );

    const afterBytes = await fs.readFile(proposalFile);
    assert.deepEqual(afterBytes, beforeBytes);
    assert.equal((await readProposals(globalDir, 'default', 'user')).length, 1);
  });

  it('같은 슬러그라도 다른 카테고리나 다른 범위는 막지 않는다', async () => {
    const globalDir = getGlobalDir(storageRoot);
    await writeProfileDocs(globalDir, 'default', {
      docs: [
        {
          category: 'workflows',
          slug: 'shared-slug',
          title: '워크플로우 항목',
          summary: '요약 1',
          body: '본문 1',
          indexEntries: ['워크플로우'],
        },
        {
          category: 'conventions',
          slug: 'shared-slug',
          title: '컨벤션 항목',
          summary: '요약 2',
          body: '본문 2',
          indexEntries: ['컨벤션'],
        },
      ],
    });
    await writeProfileDocs(
      globalDir,
      'proj-1',
      {
        docs: [{
          category: 'workflows',
          slug: 'shared-slug',
          title: '프로젝트 워크플로우 항목',
          summary: '요약 3',
          body: '본문 3',
          indexEntries: ['프로젝트'],
        }],
      },
      'project',
    );

    await applyMemoryWrite(
      storageRoot,
      parseMemoryWriteRequest({
        op: 'update',
        scope: 'user',
        profileId: 'default',
        id: 'workflows/shared-slug',
        fields: { body: '워크플로우 고침' },
      }),
    );

    const diffCatOut = await applyMemoryWrite(
      storageRoot,
      parseMemoryWriteRequest({
        op: 'update',
        scope: 'user',
        profileId: 'default',
        id: 'conventions/shared-slug',
        fields: { body: '컨벤션 고침' },
      }),
    );
    assert.match(diffCatOut, /고침 제안/);

    const diffScopeOut = await applyMemoryWrite(
      storageRoot,
      parseMemoryWriteRequest({
        op: 'update',
        scope: 'project',
        profileId: 'proj-1',
        id: 'workflows/shared-slug',
        fields: { body: '프로젝트 고침' },
      }),
    );
    assert.match(diffScopeOut, /고침 제안/);
  });
});
