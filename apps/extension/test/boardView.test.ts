// 보드 카드를 눌렀을 때 — 이 창 카드는 탭만 앞으로, 다른 창 카드는 그 폴더 창을 열고 그 세션 폴더로
// 세션 열기 요청 하나를 보낸다. 판에 없는 카드는 아무것도 하지 않는다.
import { strict as assert } from 'assert';
import { promises as fs, existsSync, readdirSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import * as vscode from 'vscode';
import { hostRequestsDir, hostResultPath, HOST_REQ_SUFFIX, HOST_SESSION_REVEAL, type HostRequest } from '@agentbridge/core';
import { BoardViewProvider } from '../src/views/boardView';
import * as chatPanelModule from '../src/views/chatPanel';
import type { BoardWindowView } from '../src/views/boardModel';

type Call = unknown[];

// 시험에서 쓰는 비공개 자리 — 판을 직접 넣고 카드 누르기를 직접 부른다.
interface BoardViewInternals {
  board: BoardWindowView[];
  open(workspaceId: string, sessionId: string): void;
}

function card(sessionId: string, sessionDir: string): BoardWindowView['cards'][number] {
  return {
    sessionId,
    sessionDir,
    name: sessionId,
    model: 'claude',
    activity: 'idle',
    timeAgo: '1m',
  } as BoardWindowView['cards'][number];
}

describe('BoardViewProvider.open — 카드 누르기', () => {
  const commands = vscode.commands as unknown as { executeCommand: (...a: unknown[]) => Promise<unknown> };
  const realExecute = commands.executeCommand;
  let calls: Call[];
  let root: string;
  let thisDir: string;
  let otherDir: string;
  let provider: BoardViewProvider;
  let view: BoardViewInternals;

  beforeEach(async () => {
    calls = [];
    commands.executeCommand = (...a: unknown[]) => {
      calls.push(a);
      return Promise.resolve(undefined);
    };
    root = await fs.mkdtemp(join(tmpdir(), 'ab-board-view-'));
    thisDir = join(root, 'ws-this', 'sessions', 's-this');
    otherDir = join(root, 'ws-other', 'sessions', 's-other');
    provider = new BoardViewProvider(vscode.Uri.file(root) as unknown as vscode.Uri);
    view = provider as unknown as BoardViewInternals;
    view.board = [
      {
        workspaceId: 'ws-this',
        workspacePath: '/projects/this',
        folderPath: '/projects/this',
        title: 'this',
        isThisWindow: true,
        cards: [card('s-this', thisDir)],
      },
      {
        workspaceId: 'ws-other',
        workspacePath: '/projects/other',
        folderPath: '/opened/other-folder',
        title: 'other',
        isThisWindow: false,
        cards: [card('s-other', otherDir)],
      },
    ] as BoardWindowView[];
  });

  afterEach(async () => {
    commands.executeCommand = realExecute;
    provider.dispose();
    await fs.rm(root, { recursive: true, force: true });
  });

  const openFolderCalls = (): Call[] => calls.filter((c) => c[0] === 'vscode.openFolder');

  // 요청 파일이 생길 때까지 기다린다. 보낸 쪽이 결과를 기다리며 남지 않도록 결과를 써서 닫는다.
  async function takeRequest(sessionDir: string): Promise<HostRequest> {
    const dir = hostRequestsDir(sessionDir);
    const find = (): string | undefined => {
      try {
        return readdirSync(dir).find((n) => n.endsWith(HOST_REQ_SUFFIX));
      } catch {
        return undefined;
      }
    };
    for (let i = 0; i < 100 && !find(); i++) await new Promise((r) => setTimeout(r, 10));
    const req = JSON.parse(await fs.readFile(join(dir, find()!), 'utf8')) as HostRequest;
    await fs.writeFile(hostResultPath(sessionDir, req.id), JSON.stringify({ id: req.id, ok: true, output: '', at: Date.now() }));
    return req;
  }

  it('이 창 카드는 탭만 앞으로 가져온다 — 폴더를 열지 않고 요청도 보내지 않는다', async () => {
    const mutable = chatPanelModule as unknown as { getActivePanel: unknown };
    const real = mutable.getActivePanel;
    const asked: string[] = [];
    let revealed = 0;
    mutable.getActivePanel = (sid: string) => {
      asked.push(sid);
      return { reveal: () => { revealed += 1; } };
    };
    try {
      view.open('ws-this', 's-this');
    } finally {
      mutable.getActivePanel = real;
    }
    assert.deepEqual(asked, ['s-this']);
    assert.equal(revealed, 1, '그 세션 탭의 reveal()이 불려야 한다');
    await new Promise((r) => setTimeout(r, 50));
    assert.deepEqual(openFolderCalls(), []);
    assert.equal(existsSync(hostRequestsDir(thisDir)), false);
    assert.equal(existsSync(thisDir), false);
  });

  it('다른 창 카드는 그 창이 연 폴더(창 표시의 경로)를 새 창으로 열고 그 세션 폴더로 세션 열기 요청 하나를 보낸다', async () => {
    view.open('ws-other', 's-other');
    const opened = openFolderCalls();
    assert.equal(opened.length, 1);
    // workspacePath('/projects/other')가 아니라 창 표시가 적은 경로다.
    assert.equal((opened[0][1] as { fsPath: string }).fsPath, '/opened/other-folder');
    assert.deepEqual(opened[0][2], { forceNewWindow: true });

    const req = await takeRequest(otherDir);
    assert.equal(req.kind, HOST_SESSION_REVEAL);
    assert.deepEqual(req.payload, { sessionId: 's-other' });
    // 다른 세션 폴더에는 아무것도 가지 않는다
    assert.equal(existsSync(hostRequestsDir(thisDir)), false);
  });

  it('지금 판에 없는 카드는 아무것도 하지 않는다', async () => {
    view.open('ws-other', 's-gone');
    view.open('ws-gone', 's-other');
    await new Promise((r) => setTimeout(r, 50));
    assert.deepEqual(calls, []);
    assert.equal(existsSync(otherDir), false);
    assert.equal(existsSync(thisDir), false);
  });
});
