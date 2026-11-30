// 오른쪽 사이드바의 열린 창 보드 (0.10.0). 보이는 동안 4초마다 한 판을 읽어 웹뷰에 보내고,
// 카드를 누르면 그 세션으로 간다. 그리기는 웹뷰(out/boardWebview.js) 몫이다.

import * as vscode from 'vscode';
import { randomBytes } from 'crypto';
import { sendHostRequest, HOST_SESSION_REVEAL } from '@agentbridge/core';
import { readBoard } from './boardSource';
import { getActivePanel } from './chatPanel';
import type { BoardWindowView } from './boardModel';
import { getSessions } from '../core/sessionRegistry';
import * as output from '../log/output';

const POLL_MS = 4000;

let requestSeq = 0;

/**
 * 닫힌 세션을 왼쪽 목록에서 누른 것과 같은 길로 연다. 그 세션이 목록에 없으면 false다.
 * 이 창 보드의 닫힌 카드와, 다른 창 보드가 보낸 탭 앞으로 요청이 쓴다.
 */
export async function openClosedSession(workspaceId: string, sessionId: string): Promise<boolean> {
  const session = (await getSessions(workspaceId)).find((s) => s.sessionId === sessionId);
  if (!session) return false;
  await vscode.commands.executeCommand('agentbridge.openSession', session);
  return true;
}

export class BoardViewProvider implements vscode.WebviewViewProvider {
  static readonly viewType = 'agentbridge.board';

  private view?: vscode.WebviewView;
  private timer?: ReturnType<typeof setInterval>;
  private reading = false;
  private readFailing = false;
  private board: BoardWindowView[] = [];
  private lastSent = '';

  /** @param assets 에셋 루트(apps/extension). 웹뷰 스크립트는 그 아래 out/에 있다. */
  constructor(private readonly assets: vscode.Uri) {}

  resolveWebviewView(webviewView: vscode.WebviewView): void {
    this.view = webviewView;
    this.lastSent = '';
    webviewView.webview.options = {
      enableScripts: true,
      localResourceRoots: [vscode.Uri.joinPath(this.assets, 'out')],
    };
    webviewView.webview.html = this.buildHtml(webviewView.webview);

    webviewView.webview.onDidReceiveMessage((msg: { type?: string; workspaceId?: string; sessionId?: string }) => {
      if (msg.type === 'ready') {
        // 웹뷰가 새로 떴다(숨었다 다시 보이면 새로 뜬다). 들고 있던 판을 먼저 주고 새로 읽는다.
        this.lastSent = '';
        this.post();
        void this.tick();
      } else if (msg.type === 'open' && msg.workspaceId && msg.sessionId) {
        this.open(msg.workspaceId, msg.sessionId);
      }
    });

    webviewView.onDidChangeVisibility(() => this.syncPolling());
    webviewView.onDidDispose(() => {
      this.stop();
      this.view = undefined;
    });
    this.syncPolling();
  }

  dispose(): void {
    this.stop();
  }

  private syncPolling(): void {
    if (this.view?.visible) {
      if (this.timer) return;
      void this.tick();
      this.timer = setInterval(() => void this.tick(), POLL_MS);
    } else {
      this.stop();
    }
  }

  private stop(): void {
    if (this.timer) clearInterval(this.timer);
    this.timer = undefined;
  }

  private async tick(): Promise<void> {
    if (this.reading) return;
    this.reading = true;
    try {
      this.board = await readBoard();
      this.readFailing = false;
      this.post();
    } catch (err) {
      // 같은 실패가 4초마다 쌓이지 않게, 실패는 한 번만 적고 읽기가 다시 성공할 때까지 입을 닫는다.
      if (!this.readFailing) output.log(`board: read failed — ${err instanceof Error ? err.message : String(err)}`);
      this.readFailing = true;
    } finally {
      this.reading = false;
    }
  }

  // 판이 바뀌었을 때만 보낸다. 같은 판을 다시 그리면 키보드 초점이 흔들린다.
  private post(): void {
    if (!this.view) return;
    const json = JSON.stringify(this.board);
    if (json === this.lastSent) return;
    this.lastSent = json;
    void this.view.webview.postMessage({ type: 'board', windows: this.board });
  }

  // 웹뷰가 보낸 것은 어느 카드인지뿐이다. 경로와 창은 호스트가 들고 있는 판에서 찾는다.
  private open(workspaceId: string, sessionId: string): void {
    const win = this.board.find((w) => w.workspaceId === workspaceId);
    const card = win?.cards.find((c) => c.sessionId === sessionId);
    if (!win || !card) return;

    if (win.isThisWindow) {
      // 이 창 세션은 탭을 앞으로 가져오고, 닫힌 세션이면 연다.
      const panel = getActivePanel(sessionId);
      if (panel) panel.reveal();
      else
        void openClosedSession(workspaceId, sessionId).catch((err) =>
          output.log(`board: open failed — ${String(err)}`),
        );
      return;
    }

    void vscode.commands.executeCommand('vscode.openFolder', vscode.Uri.file(win.folderPath), {
      forceNewWindow: true,
    });
    requestSeq += 1;
    // 결과는 기다리지 않는다. 집히지 않은 요청은 시한이 지나면 통로가 스스로 치운다.
    void sendHostRequest(card.sessionDir, {
      id: `${process.pid}-${Date.now()}-board-${requestSeq}`,
      kind: HOST_SESSION_REVEAL,
      at: Date.now(),
      payload: { sessionId },
    }).catch((err) => output.log(`board: reveal request failed — ${String(err)}`));
  }

  private buildHtml(webview: vscode.Webview): string {
    const nonce = randomBytes(16).toString('base64');
    const script = webview.asWebviewUri(vscode.Uri.joinPath(this.assets, 'out', 'boardWebview.js'));
    return `<!DOCTYPE html>
<html>
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<meta http-equiv="Content-Security-Policy"
  content="default-src 'none'; style-src ${webview.cspSource} 'nonce-${nonce}'; script-src 'nonce-${nonce}';">
<style nonce="${nonce}">
  :root {
    --board-run: var(--vscode-charts-blue, #5cc8ff);
    --board-wait: var(--vscode-charts-red, #ff5f57);
    --board-done: var(--vscode-charts-green, #5fd38d);
    --board-quiet: var(--vscode-charts-yellow, #f2b544);
    --board-idle: var(--vscode-descriptionForeground, #8c92a6);
    --board-bg: var(--vscode-sideBar-background, var(--vscode-editor-background));
    --board-edge: var(--vscode-panel-border, var(--vscode-descriptionForeground));
    /* 박스 안쪽은 바탕과 같은 색이다 — 묶음 박스는 테두리만 보인다. */
    --board-box: var(--board-bg);
    --board-card-edge: var(--vscode-widget-border, var(--board-edge));
    --board-card-bg: var(--vscode-editorWidget-background, var(--board-bg));
    /* 픽셀 모서리 — 한 픽셀 3px(테두리 굵기), 꼭짓점에서 3칸에 걸쳐 두 번 꺾는다. boardLayout의 PIXEL과 같다. */
    --px: 3px;
    --board-pixel: polygon(
      0 9px, 3px 9px, 3px 3px, 9px 3px, 9px 0,
      calc(100% - 9px) 0, calc(100% - 9px) 3px, calc(100% - 3px) 3px, calc(100% - 3px) 9px, 100% 9px,
      100% calc(100% - 9px), calc(100% - 3px) calc(100% - 9px), calc(100% - 3px) calc(100% - 3px),
      calc(100% - 9px) calc(100% - 3px), calc(100% - 9px) 100%,
      9px 100%, 9px calc(100% - 3px), 3px calc(100% - 3px), 3px calc(100% - 9px), 0 calc(100% - 9px)
    );
    /* 카드 오른쪽 위 하이라이트 — 테두리에서 한 픽셀 안쪽에, 깎인 모서리를 따라 한 픽셀 굵기로 빛을 얹는다. */
    --board-hi: color-mix(in srgb, var(--vscode-foreground) 60%, transparent);
  }
  html, body { margin: 0; padding: 0; }
  body {
    background: var(--board-bg);
    color: var(--vscode-foreground);
    font-family: var(--vscode-font-family);
    overflow-x: hidden;
    overflow-y: auto;
  }
  #board { position: relative; }
  #board svg { position: absolute; left: 0; top: 0; }
  .edge { fill: var(--board-edge); }
  .fill { fill: var(--board-box); }
  .clear { fill: var(--board-bg); }
  .ws {
    position: absolute;
    transform: translateY(-50%);
    box-sizing: border-box;
    padding: 0 4px;
    background: var(--board-bg);
    color: var(--vscode-descriptionForeground);
    font-size: 10px;
    line-height: 12px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .card {
    position: absolute;
    box-sizing: border-box;
    margin: 0;
    display: grid;
    grid-template-rows: 1fr auto;
    justify-items: center;
    border: 0;
    /* 테두리: 바깥 면을 테두리 색으로 칠하고 계단 모양으로 자른 뒤, 같은 모양의 안쪽 면(::before)을
       2px 안에 겹친다. 계단 모양은 안으로 줄여도 같은 다각형이라 굵기가 고르다. */
    background: var(--board-card-edge);
    clip-path: var(--board-pixel);
    color: var(--vscode-foreground);
    font: inherit;
    cursor: pointer;
  }
  .card::before {
    content: "";
    position: absolute;
    inset: var(--px);
    background: var(--board-card-bg);
    clip-path: var(--board-pixel);
  }
  /* 하이라이트 픽셀. 테두리에서 한 픽셀 안쪽 면의 오른쪽 위 칸(깎여 비어 있는 칸)을 기준으로, 오른쪽에서
     c칸·위에서 r칸 자리에 한 픽셀씩 그림자로 찍는다: 윗줄 c 3~7, 둘째 줄 c 1~2, 셋째 줄 c 1, 그 아래 c 0.
     계단 모양은 안으로 줄여도 같으므로 한 칸 안쪽에서도 모서리를 그대로 따라간다. */
  .card::after {
    content: "";
    position: absolute;
    top: calc(var(--px) * 2);
    right: calc(var(--px) * 2);
    width: var(--px);
    height: var(--px);
    box-shadow:
      calc(var(--px) * -3) 0 var(--board-hi), calc(var(--px) * -4) 0 var(--board-hi),
      calc(var(--px) * -5) 0 var(--board-hi), calc(var(--px) * -6) 0 var(--board-hi),
      calc(var(--px) * -7) 0 var(--board-hi),
      calc(var(--px) * -1) var(--px) var(--board-hi), calc(var(--px) * -2) var(--px) var(--board-hi),
      calc(var(--px) * -1) calc(var(--px) * 2) var(--board-hi),
      0 calc(var(--px) * 3) var(--board-hi), 0 calc(var(--px) * 4) var(--board-hi),
      0 calc(var(--px) * 5) var(--board-hi), 0 calc(var(--px) * 6) var(--board-hi),
      0 calc(var(--px) * 7) var(--board-hi);
    pointer-events: none;
  }
  .card > * { position: relative; }
  .card:hover::before { background: var(--vscode-list-hoverBackground, var(--board-card-bg)); }
  .card:focus-visible { outline: none; background: var(--vscode-focusBorder); }
  .card.wait { background: var(--board-wait); }
  .card.wait::before { inset: calc(var(--px) * 2); }
  .card.wait::after { top: calc(var(--px) * 3); right: calc(var(--px) * 3); }
  .card.closed { opacity: .7; }
  .card.closed:hover { opacity: .85; }
  .card canvas { align-self: center; image-rendering: pixelated; }
  .card .name {
    max-width: 100%;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .card .time { position: absolute; line-height: 1; color: var(--vscode-descriptionForeground); }
</style>
</head>
<body>
<div id="board"></div>
<script nonce="${nonce}" src="${script}"></script>
</body>
</html>`;
  }
}
