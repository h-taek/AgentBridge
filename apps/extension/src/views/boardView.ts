// 오른쪽 사이드바의 캐릭터 보드. core의 board.get으로 받은 판을 웹뷰에 그린다. 다시 받는 때는 board.changed·
// 붙을 때·뷰가 보일 때뿐이다(폴링 없음). 카드를 누르면 board.open으로 core가 어느 창에 열지 정한다.
// 그리기는 웹뷰(packages/ui의 board → out/boardWebview.js) 몫이다.

import * as vscode from 'vscode';
import { randomBytes } from 'crypto';
import type { Board } from '@agentbridge/ui/protocol';
import type { CoreApi } from '../core/coreApi';
import { toBoardWindows, type BoardWindowView } from './boardModel';
import * as output from '../log/output';

type CardSize = 'small' | 'medium' | 'large';

/** 보드 웹뷰가 보내는 것. 카드는 워크스페이스·세션 id로만 가리킨다. */
interface BoardMessage {
  type?: string;
  workspaceId?: string;
  sessionId?: string;
  hidden?: boolean;
  name?: string;
  /** 숨기기·꺼내기 대상 카드들. 여러 장을 한 번에 옮긴다. */
  cards?: Array<{ workspaceId?: string; sessionId?: string }>;
}

export class BoardViewProvider implements vscode.WebviewViewProvider {
  static readonly viewType = 'agentbridge.board';

  private view?: vscode.WebviewView;
  private board: BoardWindowView[] = [];
  /** 마지막으로 받은 판. 'N분 전' 표시는 시간이 가면 달라지므로 이것으로 화면 쪽에서 다시 만든다. */
  private raw: Board | undefined;
  private timer: ReturnType<typeof setInterval> | undefined;
  private lastSent = '';

  /**
   * @param assets 에셋 루트(apps/extension). 웹뷰 스크립트는 그 아래 out/에 있다.
   */
  constructor(
    private readonly assets: vscode.Uri,
    private readonly api: CoreApi,
    /** '방금·N분 전' 표시를 다시 그리는 주기(ms). core를 부르지 않고 받아 둔 판의 시각 표시만 새로 센다. */
    private readonly relativeTimeMs = 60_000,
  ) {}

  /** core 이벤트를 받아 다시 그리게 이어 붙인다. */
  subscribe(): vscode.Disposable[] {
    return [
      this.api.on('board.changed', () => void this.load()),
      this.api.onConnected(() => void this.load()),
    ];
  }

  resolveWebviewView(webviewView: vscode.WebviewView): void {
    this.view = webviewView;
    this.lastSent = '';
    webviewView.webview.options = {
      enableScripts: true,
      localResourceRoots: [vscode.Uri.joinPath(this.assets, 'out')],
    };
    webviewView.webview.html = this.buildHtml(webviewView.webview);

    webviewView.webview.onDidReceiveMessage((msg: BoardMessage) => {
      if (msg.type === 'ready') {
        // 웹뷰가 새로 떴다(숨었다 다시 보이면 새로 뜬다). 들고 있던 판을 먼저 주고 새로 받는다.
        this.lastSent = '';
        this.post();
        void this.load();
      } else if (msg.type === 'open' && msg.workspaceId && msg.sessionId) {
        void this.open(msg.workspaceId, msg.sessionId);
      } else if (msg.type === 'hide' && Array.isArray(msg.cards)) {
        void this.write('hide', this.setHidden(msg.cards, msg.hidden === true));
      } else if (msg.type === 'renameSession' && msg.workspaceId && msg.sessionId && msg.name?.trim()) {
        void this.write('rename session', this.api.session.rename({ sessionId: msg.sessionId, title: msg.name.trim() }));
      } else if (msg.type === 'renameWorkspace' && msg.workspaceId && msg.name?.trim()) {
        void this.write(
          'rename workspace',
          this.api.board.renameWorkspace({ workspaceId: msg.workspaceId, title: msg.name.trim() }),
        );
      }
    });

    webviewView.onDidChangeVisibility(() => {
      if (webviewView.visible) void this.load();
    });
    const config = vscode.workspace.onDidChangeConfiguration((e) => {
      if (e.affectsConfiguration('agentbridge.board.cardSize')) this.post();
    });
    this.timer = setInterval(() => this.rebuild(), this.relativeTimeMs);
    this.timer.unref?.();
    webviewView.onDidDispose(() => {
      if (this.timer) clearInterval(this.timer);
      this.timer = undefined;
      config.dispose();
      this.view = undefined;
    });
    if (webviewView.visible) void this.load();
  }

  private async load(): Promise<void> {
    try {
      this.raw = await this.api.board.get({});
      this.rebuild();
    } catch (err) {
      output.log(`board: read failed — ${err instanceof Error ? err.message : String(err)}`);
    }
  }

  private rebuild(): void {
    if (!this.raw) return;
    this.board = toBoardWindows(this.raw, this.api.workspace()?.workspaceId ?? undefined, Date.now());
    this.post();
  }

  // 판이 바뀌었을 때만 보낸다. 같은 판을 다시 그리면 키보드 초점이 흔들린다.
  private post(): void {
    if (!this.view) return;
    const cardSize = vscode.workspace.getConfiguration('agentbridge').get<CardSize>('board.cardSize', 'medium');
    const json = JSON.stringify([this.board, cardSize]);
    if (json === this.lastSent) return;
    this.lastSent = json;
    void this.view.webview.postMessage({
      type: 'board',
      windows: this.board,
      cardSize,
      // 숨김 칸의 마우스오버 설명. 칸은 늘 보이고, 무엇을 하는 칸인지는 이 한 줄로만 알린다.
      hideHint: vscode.l10n.t('Drag a card here to hide it. Click to show hidden cards.'),
    });
  }

  // 판을 바꾸는 요청이 실패하면 기록만 한다. 성공하면 core가 board.changed를 보내 다시 그린다.
  private async write(what: string, done: Promise<unknown>): Promise<void> {
    try {
      await done;
    } catch (err) {
      output.log(`board: ${what} failed — ${String(err)}`);
    }
  }

  private async setHidden(cards: Array<{ workspaceId?: string; sessionId?: string }>, hidden: boolean): Promise<void> {
    const sessionIds = cards.flatMap((c) => (typeof c.sessionId === 'string' ? [c.sessionId] : []));
    if (sessionIds.length > 0) await this.api.board.setHidden({ sessionIds, hidden });
  }

  // 웹뷰가 보낸 것은 어느 카드인지뿐이다. 어느 창에 열지는 core가 정한다(spec/03 7.3절) — 연 창이 없으면
  // 돌려받은 폴더를 새 창으로 연다. 지금 판에 없는 카드는 아무것도 하지 않는다.
  async open(workspaceId: string, sessionId: string): Promise<void> {
    const card = this.board.find((w) => w.workspaceId === workspaceId)?.cards.find((c) => c.sessionId === sessionId);
    if (!card) return;
    try {
      const r = await this.api.board.open({ sessionId });
      if (r.needsWindow) {
        await vscode.commands.executeCommand('vscode.openFolder', vscode.Uri.file(r.needsWindow), { forceNewWindow: true });
      }
    } catch (err) {
      output.log(`board: open failed — ${String(err)}`);
    }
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
    /* 워크스페이스 박스 색. 빨강은 캐릭터의 승인 대기 색으로 남겨 두어 뺀다. */
    --board-ws-0: var(--vscode-charts-blue, #5cc8ff);
    --board-ws-1: var(--vscode-charts-green, #5fd38d);
    --board-ws-2: var(--vscode-charts-yellow, #f2b544);
    --board-ws-3: var(--vscode-charts-orange, #f28c44);
    --board-ws-4: var(--vscode-charts-purple, #b180d7);
    /* 숨김 묶음 박스 색 (spec/05 §7). */
    --board-hidden: color-mix(in srgb, var(--vscode-descriptionForeground, #8c92a6) 50%, transparent);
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
    /* 카드 오른쪽 위 하이라이트 — 테두리에서 한 픽셀 안쪽에, 깎인 모서리를 따라 한 픽셀 굵기로 빛을 얹는다.
       닫힌 카드는 흑백이고, 열린 카드는 묶음 테두리 색을 흰색 쪽으로 밝힌 색이다(.card:not(.closed)). */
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
  .edge { fill: var(--ws, var(--board-edge)); }
  .fill { fill: var(--board-box); }
  .clear { fill: var(--board-bg); }
  /* 워크스페이스 이름표 — 박스 위 선에 붙어 아래로 내려오는 꼬리표. 첫 카드 윗부분에 겹친다. 아래 두
     모서리를 한 픽셀(3px) 계단으로 깎는다. 글자는 바탕색이라 테마가 밝으면 흰 글자가 된다. */
  .ws {
    position: absolute;
    z-index: 2;
    box-sizing: border-box;
    padding: 3px 7px;
    background: var(--ws);
    color: var(--board-bg);
    font-size: 10px;
    line-height: 12px;
    font-weight: 800;
    white-space: nowrap;
    clip-path: polygon(0 0, 100% 0, 100% calc(100% - 3px), calc(100% - 3px) calc(100% - 3px),
      calc(100% - 3px) 100%, 3px 100%, 3px calc(100% - 3px), 0 calc(100% - 3px));
  }
  .ws > span { display: block; overflow: hidden; text-overflow: ellipsis; cursor: text; }
  /* 이름 바로 고치기 입력칸 (spec/05 §8) */
  .rename {
    box-sizing: border-box;
    width: 100%;
    min-width: 60px;
    padding: 0 3px;
    border: 1px solid var(--vscode-focusBorder);
    outline: none;
    background: var(--vscode-input-background);
    color: var(--vscode-input-foreground);
    font: inherit;
  }
  .ws .rename { width: 140px; font-weight: 800; }
  .card {
    position: absolute;
    box-sizing: border-box;
    user-select: none;
    touch-action: none;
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
  .card:not(.closed) { --board-hi: color-mix(in srgb, var(--ws), #fff 55%); }
  .card > * { position: relative; }
  .card:hover::before { background: var(--vscode-list-hoverBackground, var(--board-card-bg)); }
  .card:focus-visible { outline: none; background: var(--vscode-focusBorder); }
  .card.closed { opacity: .7; }
  .card.closed:hover { opacity: .85; }
  .card.hidden { opacity: .45; }
  .card.hidden:hover { opacity: .6; }
  /* 끄는 동안 — 원래 자리는 흐리게 남기고, 복사본이 포인터를 따라온다. */
  .card.lifted { opacity: .25; }
  .card.ghost { position: fixed; z-index: 10; pointer-events: none; opacity: .9; }
  /* 여러 장을 끌 때 끄는 카드에 붙는 장수 */
  .card.ghost .count {
    position: absolute;
    right: 6px;
    bottom: 6px;
    padding: 0 5px;
    background: var(--vscode-badge-background, var(--vscode-focusBorder));
    color: var(--vscode-badge-foreground, #fff);
    font-size: 11px;
    line-height: 16px;
    font-weight: 700;
  }
  /* Shift+클릭으로 고른 카드 — 안쪽 면을 회색으로 칠한다. 호버(list-hoverBackground)보다 한 단계 밝다. */
  .card.selected::before {
    background: var(--vscode-list-inactiveSelectionBackground, color-mix(in srgb, var(--vscode-foreground) 18%, var(--board-card-bg)));
  }
  .card.selected { opacity: 1; }
  body.dragging, body.dragging * { cursor: grabbing !important; }
  /* 숨김 칸 — 뱀 순서 맨 끝 한 칸. 늘 보인다. 숫자는 숨긴 카드 수(없으면 비움)다. */
  .zone {
    position: absolute;
    box-sizing: border-box;
    display: grid;
    grid-template-rows: 1fr auto;
    justify-items: center;
    align-items: center;
    padding: 10px 10px 14px;
    background: var(--board-card-edge);
    clip-path: var(--board-pixel);
    cursor: pointer;
  }
  .zone::before {
    content: "";
    position: absolute;
    inset: var(--px);
    background: var(--board-bg);
    clip-path: var(--board-pixel);
  }
  .zone > * { position: relative; image-rendering: pixelated; }
  .zone .count { min-height: 17px; font-size: 13px; line-height: 17px; font-weight: 600; color: var(--vscode-descriptionForeground); }
  .zone.open { background: var(--vscode-descriptionForeground); }
  .zone.empty { cursor: default; }
  .zone.over { background: var(--vscode-foreground); }
  .card canvas { align-self: center; image-rendering: pixelated; }
  .card .name {
    max-width: 100%;
    cursor: text;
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
