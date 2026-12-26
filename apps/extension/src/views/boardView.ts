// 오른쪽 사이드바의 캐릭터 보드. core의 board.get으로 받은 판을 웹뷰에 그린다. 다시 받는 때는 board.changed·
// 붙을 때·뷰가 보일 때뿐이다(폴링 없음). 카드를 누르면 board.open으로 core가 어느 창에 열지 정한다.
// 그리기는 웹뷰(packages/ui의 board → out/boardWebview.js·.css) 몫이다.

import * as vscode from 'vscode';
import { randomBytes } from 'crypto';
import type { Board } from '@ergane/ui/protocol';
import type { CoreApi } from '../core/coreApi';
import { isScratchpad } from '@ergane/ui/scratchpad';
import { toBoardWindows, type BoardWindowView } from './boardModel';
import { relativeTimeLabels } from './sessionsViewModel';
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
  static readonly viewType = 'ergane.board';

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
      if (e.affectsConfiguration('ergane.board.cardSize')) this.post();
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
    this.board = toBoardWindows(
      this.raw,
      this.api.workspace()?.workspaceId ?? undefined,
      Date.now(),
      { scratchpadPath: this.api.scratchpadPath(), label: vscode.l10n.t('No folder') },
      relativeTimeLabels((m) => vscode.l10n.t(m)),
    );
    this.post();
  }

  // 판이 바뀌었을 때만 보낸다. 같은 판을 다시 그리면 키보드 초점이 흔들린다.
  private post(): void {
    if (!this.view) return;
    const cardSize = vscode.workspace.getConfiguration('ergane').get<CardSize>('board.cardSize', 'medium');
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
        // '폴더 없음' 워크스페이스는 폴더 없는 새 창이 연다(그 창이 scratchpad를 알리면 core가 그 창에 세션을 연다, spec/02 2.9절).
        if (isScratchpad(r.needsWindow, this.api.scratchpadPath())) {
          await vscode.commands.executeCommand('workbench.action.newWindow');
        } else {
          await vscode.commands.executeCommand('vscode.openFolder', vscode.Uri.file(r.needsWindow), { forceNewWindow: true });
        }
      }
    } catch (err) {
      output.log(`board: open failed — ${String(err)}`);
    }
  }

  private buildHtml(webview: vscode.Webview): string {
    const nonce = randomBytes(16).toString('base64');
    const script = webview.asWebviewUri(vscode.Uri.joinPath(this.assets, 'out', 'boardWebview.js'));
    const style = webview.asWebviewUri(vscode.Uri.joinPath(this.assets, 'out', 'boardWebview.css'));
    return `<!DOCTYPE html>
<html>
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<meta http-equiv="Content-Security-Policy"
  content="default-src 'none'; style-src ${webview.cspSource} 'nonce-${nonce}'; script-src 'nonce-${nonce}';">
<link rel="stylesheet" href="${style}">
<style nonce="${nonce}">
  html, body { margin: 0; padding: 0; height: 100%; }
  body { background: var(--vscode-sideBar-background, var(--vscode-editor-background)); overflow: hidden; }
  /* 보드 칸이 웹뷰 전체이고 그 칸이 스크롤한다. 그리기·색은 board.css(packages/ui)가 맡는다. */
  #board { height: 100%; }
</style>
</head>
<body>
<div id="board"></div>
<script nonce="${nonce}" src="${script}"></script>
</body>
</html>`;
  }
}
