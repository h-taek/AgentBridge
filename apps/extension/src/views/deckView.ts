// 오른쪽 사이드바의 열린 창 덱 (0.10.0). 보이는 동안 4초마다 한 판을 읽어 웹뷰에 보내고,
// 카드를 누르면 그 세션으로 간다. 그리기는 웹뷰(out/deckWebview.js) 몫이다.

import * as vscode from 'vscode';
import { randomBytes } from 'crypto';
import { sendHostRequest, HOST_SESSION_REVEAL } from '@agentbridge/core';
import { readDeck } from './deckSource';
import { getActivePanel } from './chatPanel';
import type { DeckWindowView } from './deckModel';
import * as output from '../log/output';

const POLL_MS = 4000;

let requestSeq = 0;

export class DeckViewProvider implements vscode.WebviewViewProvider {
  static readonly viewType = 'agentbridge.deck';

  private view?: vscode.WebviewView;
  private timer?: ReturnType<typeof setInterval>;
  private reading = false;
  private readFailing = false;
  private deck: DeckWindowView[] = [];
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
      this.deck = await readDeck();
      this.readFailing = false;
      this.post();
    } catch (err) {
      // 같은 실패가 4초마다 쌓이지 않게, 실패는 한 번만 적고 읽기가 다시 성공할 때까지 입을 닫는다.
      if (!this.readFailing) output.log(`deck: read failed — ${err instanceof Error ? err.message : String(err)}`);
      this.readFailing = true;
    } finally {
      this.reading = false;
    }
  }

  // 판이 바뀌었을 때만 보낸다. 같은 판을 다시 그리면 키보드 초점이 흔들린다.
  private post(): void {
    if (!this.view) return;
    const json = JSON.stringify(this.deck);
    if (json === this.lastSent) return;
    this.lastSent = json;
    void this.view.webview.postMessage({ type: 'deck', windows: this.deck });
  }

  // 웹뷰가 보낸 것은 어느 카드인지뿐이다. 경로와 창은 호스트가 들고 있는 판에서 찾는다.
  private open(workspaceId: string, sessionId: string): void {
    const win = this.deck.find((w) => w.workspaceId === workspaceId);
    const card = win?.cards.find((c) => c.sessionId === sessionId);
    if (!win || !card) return;

    if (win.isThisWindow) {
      // 이 창 세션은 열린 탭만 앞으로 가져온다. 탭이 없으면 새로 열지 않는다.
      getActivePanel(sessionId)?.reveal();
      return;
    }

    void vscode.commands.executeCommand('vscode.openFolder', vscode.Uri.file(win.workspacePath), {
      forceNewWindow: true,
    });
    requestSeq += 1;
    // 결과는 기다리지 않는다. 집히지 않은 요청은 시한이 지나면 통로가 스스로 치운다.
    void sendHostRequest(card.sessionDir, {
      id: `${process.pid}-${Date.now()}-deck-${requestSeq}`,
      kind: HOST_SESSION_REVEAL,
      at: Date.now(),
      payload: { sessionId },
    }).catch((err) => output.log(`deck: reveal request failed — ${String(err)}`));
  }

  private buildHtml(webview: vscode.Webview): string {
    const nonce = randomBytes(16).toString('base64');
    const script = webview.asWebviewUri(vscode.Uri.joinPath(this.assets, 'out', 'deckWebview.js'));
    return `<!DOCTYPE html>
<html>
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<meta http-equiv="Content-Security-Policy"
  content="default-src 'none'; style-src ${webview.cspSource} 'nonce-${nonce}'; script-src 'nonce-${nonce}';">
<style nonce="${nonce}">
  :root {
    --deck-run: var(--vscode-charts-blue, #5cc8ff);
    --deck-wait: var(--vscode-charts-red, #ff5f57);
    --deck-done: var(--vscode-charts-green, #5fd38d);
    --deck-quiet: var(--vscode-charts-yellow, #f2b544);
    --deck-idle: var(--vscode-descriptionForeground, #8c92a6);
    --deck-bg: var(--vscode-sideBar-background, var(--vscode-editor-background));
    --deck-edge: var(--vscode-panel-border, var(--vscode-descriptionForeground));
    /* 박스 안쪽 — 덱 바탕과 다른 색이어야 박스가 테두리만이 아니라 면으로 읽힌다. 테마 색 중 사이드바 바탕과
       늘 다른 것이 없어(Dark Modern은 sideBarSectionHeader와 sideBar가 같다) 바탕에 글자색을 조금 섞는다. */
    --deck-box: color-mix(in srgb, var(--vscode-foreground) 5%, var(--deck-bg));
  }
  html, body { margin: 0; padding: 0; }
  body {
    background: var(--deck-bg);
    color: var(--vscode-foreground);
    font-family: var(--vscode-font-family);
    overflow-x: hidden;
    overflow-y: auto;
  }
  #deck { position: relative; }
  #deck svg { position: absolute; left: 0; top: 0; }
  .edge { fill: var(--deck-edge); }
  .fill { fill: var(--deck-box); }
  .ws {
    position: absolute;
    transform: translateY(-50%);
    box-sizing: border-box;
    padding: 0 4px;
    background: var(--deck-bg);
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
    grid-template-rows: 1fr auto auto;
    justify-items: center;
    align-items: end;
    border: 1px solid var(--vscode-widget-border, var(--deck-edge));
    border-radius: 4px;
    background: var(--vscode-editorWidget-background, var(--deck-bg));
    color: var(--vscode-foreground);
    font: inherit;
    cursor: pointer;
  }
  .card:hover { background: var(--vscode-list-hoverBackground); }
  .card:focus-visible { outline: 1px solid var(--vscode-focusBorder); outline-offset: 1px; }
  .card.wait { border-color: var(--deck-wait); box-shadow: inset 0 0 0 1px var(--deck-wait); }
  .card canvas { align-self: center; image-rendering: pixelated; }
  .card .name {
    max-width: 100%;
    font-size: 11px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .card .time { font-size: 10px; color: var(--vscode-descriptionForeground); }
</style>
</head>
<body>
<div id="deck"></div>
<script nonce="${nonce}" src="${script}"></script>
</body>
</html>`;
  }
}
