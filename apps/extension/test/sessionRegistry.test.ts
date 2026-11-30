import { strict as assert } from 'assert';
import { promises as fs } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import * as workspaceStore from '../src/core/workspaceStore';
import { getWorkspaceStore } from '../src/core/coreInstances';
import {
  getSessions,
  registerSession,
  markSessionOpened,
  renameSession,
  markSessionClosed,
  pickNamingCli,
  filterAndSortSessions,
} from '../src/core/sessionRegistry';
import { initCoreForTest } from './helpers';

describe('sessionRegistry', () => {
  let storagePath: string;
  let wid: string;

  beforeEach(async () => {
    storagePath = await fs.mkdtemp(join(tmpdir(), 'agentbridge-test-'));
    initCoreForTest(storagePath);
    // 실제 익스텐션 흐름과 동일 — getOrCreateWorkspaceId가 mapping + 정상 schema workspace.json 생성.
    wid = workspaceStore.getOrCreateWorkspaceId('/tmp/agentbridge-test-project');
  });

  afterEach(async () => {
    await fs.rm(storagePath, { recursive: true, force: true });
  });

  it('returns an empty list for a fresh workspace', async () => {
    const sessions = await getSessions(wid);
    assert.deepEqual(sessions, []);
  });

  it('repairs an old-schema (empty) workspace.json and returns empty list', async () => {
    // 옛 schema 흔적 시뮬레이션 — 빈 객체 workspace.json. readWorkspaceMeta의 repair fallback이
    // 정상 schema로 복구해야 한다. (과거 sessions.json + .broken 백업 방식은 core 통합 때 repair로 대체)
    const metaPath = join(workspaceStore.getWorkspacePath(wid), 'workspace.json');
    await fs.writeFile(metaPath, '{}', 'utf8');

    const sessions = await getSessions(wid);
    assert.deepEqual(sessions, []);

    // repair 후 workspace.json이 정상 schema로 복구되었는지 확인.
    const repaired = JSON.parse(await fs.readFile(metaPath, 'utf8'));
    assert.equal(repaired.workspaceId, wid);
    assert.ok(Array.isArray(repaired.sessions));
  });

  it('registers a session and reads it back', async () => {
    // 실제 익스텐션 흐름과 동일하게 UUID 형식 sessionId 사용 (addSession이 UUID 형식을 강제 — V-04).
    const sid = '12345678-1234-1234-1234-123456789abc';
    await registerSession(wid, sid, 'claude');
    const sessions = await getSessions(wid);
    assert.equal(sessions.length, 1);
    assert.equal(sessions[0].sessionId, sid);
    assert.equal(sessions[0].model, 'claude');
  });

  it('rejects a non-UUID sessionId (V-04 path traversal guard)', async () => {
    await assert.rejects(() => registerSession(wid, '../escape', 'claude'), /invalid sessionId/);
  });

  it('markSessionOpened가 lastOpenedAt을 갱신하고 다른 필드를 덮지 않는다', async () => {
    const sid = '12345678-1234-1234-1234-123456789abc';
    await registerSession(wid, sid, 'claude');
    await renameSession(wid, sid, '내 세션');
    await markSessionClosed(wid, sid);

    await markSessionOpened(wid, sid);

    const sessions = await getSessions(wid);
    assert.equal(sessions[0].name, '내 세션');
    assert.equal(sessions[0].active, false);
    assert.equal(sessions[0].lastOpenedAt !== undefined, true);
  });

  it('addSession init의 subModel·subEffort·parentSessionId·agentName을 저장하고 toLegacy로 되돌린다 (0.8.0)', async () => {
    const parentSid = '11111111-1111-4111-8111-111111111111';
    const subSid = '22222222-2222-4222-8222-222222222222';
    const haikuSid = '33333333-3333-4333-8333-333333333333';
    const store = getWorkspaceStore();

    await store.addSession(wid, 'claude', 'cli', parentSid);
    await store.addSession(wid, 'claude', 'cli', subSid, {
      parentSessionId: parentSid,
      agentName: 'golden-gate',
      subModel: 'opus',
      subEffort: 'high',
    });
    // effort가 없는 모델이면 subModel만 남고 subEffort는 기록하지 않는다.
    await store.addSession(wid, 'claude', 'cli', haikuSid, {
      parentSessionId: parentSid,
      agentName: 'tower-bridge',
      subModel: 'claude-haiku-4-5-20251001',
    });

    const sessions = await getSessions(wid);
    const main = sessions.find((s) => s.sessionId === parentSid)!;
    const sub = sessions.find((s) => s.sessionId === subSid)!;
    const haiku = sessions.find((s) => s.sessionId === haikuSid)!;

    assert.equal(main.subModel, undefined);
    assert.equal(main.subEffort, undefined);

    assert.equal(sub.parentSessionId, parentSid);
    assert.equal(sub.agentName, 'golden-gate');
    assert.equal(sub.subModel, 'opus');
    assert.equal(sub.subEffort, 'high');

    assert.equal(haiku.parentSessionId, parentSid);
    assert.equal(haiku.agentName, 'tower-bridge');
    assert.equal(haiku.subModel, 'claude-haiku-4-5-20251001');
    assert.equal(haiku.subEffort, undefined);

    // JSON 원문에서도 없는 선택 칸은 키 자체가 빠진다.
    const raw = JSON.parse(await fs.readFile(join(workspaceStore.getWorkspacePath(wid), 'workspace.json'), 'utf8'));
    const rawHaiku = raw.sessions.find((s: { sessionId: string }) => s.sessionId === haikuSid);
    assert.equal('subEffort' in rawHaiku, false);
  });
});

describe('자동 명명이 도는 하니스 (0.5.0 W7)', () => {
  const mk = (id: string, model: 'claude' | 'codex' | 'agy', active: boolean, at: string, parent?: string) =>
    ({
      sessionId: id,
      workspaceId: 'w1',
      model,
      name: id,
      createdAt: at,
      lastActiveAt: at,
      active,
      parentSessionId: parent,
    }) as never;

  it('열려 있는 메인 세션 중 가장 최근 대화한 것의 하니스를 쓴다', () => {
    const sessions = [
      mk('a', 'claude', true, '2026-06-25T00:00:00.000Z'),
      mk('b', 'codex', true, '2026-06-25T01:00:00.000Z'),
    ];
    assert.equal(pickNamingCli(sessions, 'agy'), 'codex');
  });

  it('닫힌 세션은 후보가 아니다', () => {
    const sessions = [
      mk('a', 'claude', true, '2026-06-25T00:00:00.000Z'),
      mk('b', 'codex', false, '2026-06-25T02:00:00.000Z'),
    ];
    assert.equal(pickNamingCli(sessions, 'agy'), 'claude');
  });

  it('서브 세션은 후보가 아니다 — 사용자가 고른 자리가 아니다', () => {
    const sessions = [
      mk('a', 'claude', true, '2026-06-25T00:00:00.000Z'),
      mk('sub', 'agy', true, '2026-06-25T03:00:00.000Z', 'a'),
    ];
    assert.equal(pickNamingCli(sessions, 'codex'), 'claude');
  });

  it('후보가 없으면 명명 대상 세션의 하니스로 떨어진다', () => {
    assert.equal(pickNamingCli([], 'agy'), 'agy');
  });
});

describe('filterAndSortSessions — 왼쪽 목록과 보드가 같이 쓰는 거름·정렬', () => {
  const base = { createdAt: '2026-01-01T00:00:00.000Z' };
  it('정리된 서브를 빼고, 열린 것이 먼저, 최근 대화(없으면 생성) 순이다', () => {
    const input = [
      { id: 'closed-new', ...base, closedAt: 'x', lastChattedAt: '2026-05-01T00:00:00.000Z' },
      { id: 'open-old', ...base, closedAt: null, lastChattedAt: '2026-02-01T00:00:00.000Z' },
      { id: 'cleaned', ...base, closedAt: 'x', cleanedAt: 'y' },
      { id: 'open-new', ...base, closedAt: null, lastChattedAt: '2026-04-01T00:00:00.000Z' },
      { id: 'open-never-chatted', createdAt: '2026-03-01T00:00:00.000Z', closedAt: null },
    ];
    assert.deepEqual(
      filterAndSortSessions(input).map((s) => s.id),
      ['open-new', 'open-never-chatted', 'open-old', 'closed-new'],
    );
  });

  it('입력 배열을 바꾸지 않는다', () => {
    const input = [
      { id: 'a', ...base, closedAt: 'x' },
      { id: 'b', ...base, closedAt: null },
    ];
    filterAndSortSessions(input);
    assert.deepEqual(input.map((s) => s.id), ['a', 'b']);
  });
});
