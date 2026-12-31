import * as vscode from 'vscode';
import { randomBytes } from 'crypto';
import * as path from 'path';
import * as fs from 'fs';
import type { PickedElement } from '@ergane/ui/payload';
import type { CoreApi } from '../core/coreApi';
import { assetRootUri } from '../core/assetRoot';
import * as output from '../log/output';
import { candidateSessions, docRelativePath, toViewerSessions, type ViewerSession } from './viewerSessions';
import { navStep, navCan, zoomStep, parseZoom } from '@ergane/ui/viewerNav';

// HTML 뷰어 (0.7.0 spec 3.1·3.4). 에이전트가 만든 로컬 HTML을 앱 안에서 보고, 요소를 짚어
// 고른 세션에 되돌려준다.
//
// 웹뷰에 HTML을 직접 넣지 않는다. 127.0.0.1의 정적 서버가 서빙하고 웹뷰는 그것을 iframe으로
// 싣는다 — 그 페이지는 에이전트가 쓴 코드라 우리 출처 안에 들이지 않는다(spec 3.1).
//
// 기동이 두 단계인 이유는 웹뷰 출처를 알려주는 API가 없어서다. Webview에 origin이 없고
// cspSource는 `'self' https://*.<cdn>` 문자열이라 출처가 아니다. 그래서 기동 화면을 먼저 띄워
// 웹뷰에게 window.origin을 묻고, 받은 값으로 서버를 띄운 뒤 포트를 frame-src에 박아 HTML을
// 다시 만든다. 출처는 (뷰 타입, 익스텐션 id)로 정해져 다시 띄워도 같은 값이 온다.
//
// 사용자가 치는 글과 세션 이름은 iframe 안에 두지 않는다. 인라인 패널과 세션 선택 창은 웹뷰가
// 그리고, 안쪽은 요소의 화면 좌표만 보낸다(spec 3.4).
//
// 화면은 docs/plan/mockups/extension/viewer_panel.html에서 합의한 것을 옮긴 것이다.

type ViewerState = 'missing' | 'serverError';

/** 요소를 보낼 글을 만드는 함수(packages/ui의 payload). 익스텐션 시험이 ui의 런타임 값을 못 읽어 밖에서 받는다. */
export type BuildPrompt = (docPath: string, el: PickedElement, note: string) => string;

interface FromWebview {
  t?: string;
  origin?: string;
  /** 페이지 이동 번호. 웹뷰가 이동마다 올린다(pageReady·send가 싣는다). */
  nav?: number;
  /** 보내기 요청 번호. 웹뷰가 보낼 때마다 올리고 sent 답이 그대로 싣는다. */
  req?: number;
  url?: string;
  sessionId?: string;
  el?: PickedElement;
  note?: string;
  on?: boolean;
}

// 웹뷰가 넘긴 요소 정보의 모양. 보는 HTML은 에이전트가 만든 임의 페이지라 가짜 값이 올 수 있다.
export function isPickedElement(el: unknown): el is PickedElement {
  if (typeof el !== 'object' || el === null) return false;
  const e = el as Record<string, unknown>;
  return (
    Number.isInteger(e.line) &&
    (e.line as number) >= 0 &&
    typeof e.lineIsAncestor === 'boolean' &&
    typeof e.selector === 'string' &&
    typeof e.tag === 'string' &&
    typeof e.text === 'string'
  );
}

// 탭 제목은 지금 페이지의 파일 이름이다(0.8.0 spec/04 §3).
export function pageTitle(page: string): string {
  return path.basename(page);
}

// 소스 보기는 지금 페이지를 열고, 닫는 뷰어 탭은 처음 연 파일로 찾는다. 지금 페이지가
// 지워졌으면 탭의 파일을 연다(0.8.0 spec/04 §3).
export function sourceTarget(
  t: { uri: string; page: string },
  exists: (p: string) => boolean,
): { open: string; close: string } {
  return {
    open: exists(t.page) ? t.page : t.uri,
    close: t.uri,
  };
}

// 서버 루트와 첫 페이지를 고른다. 바로가기(심링크)로 연 파일은 실제 위치를 품은 워크스페이스
// 폴더에서 내보낸다 — 서버는 실제 위치가 루트 밖이면 막으므로, 바로가기가 든 폴더를 루트로
// 잡으면 열리지 않는다. 실제 위치를 품은 폴더가 없으면(워크스페이스 자체가 바로가기) 연 경로의
// 폴더를 쓴다. 서버가 루트도 실제 위치로 풀어 비교하므로 그대로 열린다.
export function serveTarget(
  file: string,
  folderOf: (p: string) => string | undefined,
  realpath: (p: string) => string,
): { root: string; file: string } | undefined {
  let real = file;
  try {
    real = realpath(file);
  } catch {
    // 실제 위치를 못 구하면 연 경로로 간다.
  }
  const realRoot = folderOf(real);
  if (realRoot) return { root: realRoot, file: real };
  const root = folderOf(file);
  return root ? { root, file } : undefined;
}

// 웹뷰가 로드하는 이미지. 모델 로고는 세션 목록·탭이 쓰는 것과 같은 파일이다.
export interface ViewerAssets {
  claude: string;
  codex: string;
  agy: string;
  opencode: string;
  hermes: string;
  brand: string;
}

export class HtmlViewerProvider implements vscode.CustomReadonlyEditorProvider, vscode.Disposable {
  static readonly viewType = 'ergane.htmlViewer';

  // 패널 하나에 뷰어 하나. VS Code가 같은 패널로 resolve를 다시 부르면(탭 이동·복원) 뷰어가
  // 둘이 되고, 메시지 수신기도 둘이 되어 보낸 것이 두 번 간다.
  private readonly live = new Map<vscode.WebviewPanel, Viewer>();
  private active: Viewer | undefined;

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly api: CoreApi,
    private readonly buildPrompt: BuildPrompt,
  ) {}

  // 커스텀 에디터는 문서 모델을 우리가 만든다. 뷰어는 읽기 전용이라 uri 말고 들 것이 없다.
  openCustomDocument(uri: vscode.Uri): vscode.CustomDocument {
    return { uri, dispose: (): void => undefined };
  }

  resolveCustomEditor(doc: vscode.CustomDocument, panel: vscode.WebviewPanel): void {
    const existing = this.live.get(panel);
    if (existing) {
      output.log(`viewer: resolve 재호출 — 기존 뷰어를 쓴다 (${doc.uri.fsPath})`);
      this.active = existing;
      return;
    }

    const viewer = new Viewer(doc.uri, panel, this.extensionUri, this.api, this.buildPrompt);
    this.live.set(panel, viewer);
    this.active = viewer;
    output.log(`viewer: resolve ${doc.uri.fsPath}`);
    panel.onDidChangeViewState(() => {
      if (panel.active) this.active = viewer;
    });
    panel.onDidDispose(() => {
      this.live.delete(panel);
      if (this.active === viewer) this.active = undefined;
      viewer.dispose();
    });
    viewer.start();
  }

  // 소스로 돌아가는 명령이 쓴다. activeCustomEditorId는 어느 뷰 타입인지만 알려주고 무엇을
  // 열고 있는지는 안 알려준다.
  activeTarget(): { uri: vscode.Uri; page: vscode.Uri } | undefined {
    if (!this.active) return undefined;
    const { open } = sourceTarget(
      { uri: this.active.uri.fsPath, page: this.active.page.fsPath },
      fs.existsSync,
    );
    return {
      uri: this.active.uri,
      page: open === this.active.page.fsPath ? this.active.page : this.active.uri,
    };
  }

  // 익스텐션이 내려갈 때 남은 서버를 전부 내린다. 탭 닫힘만 처리하면 창을 통째로 닫을 때
  // 포트가 남는다(spec 3.5).
  dispose(): void {
    for (const viewer of this.live.values()) viewer.dispose();
    this.live.clear();
  }
}

class Viewer {
  page: vscode.Uri;
  private root = '';
  /** core가 연 뷰어. 탭을 닫거나 다시 시도하면 viewer.close로 닫는다. */
  private viewerId: string | undefined;
  private subs: vscode.Disposable[] = [];
  private disposed = false;
  private started = false;
  private agentMode = false;
  private pendingReload = false;
  private chosen = '';
  private sessions: ViewerSession[] = [];
  // 선택창이 열려 있는 동안만 sessions.changed를 받아 목록을 다시 센다(다른 화면이 연 서브도 포함).
  private pickSub: vscode.Disposable | undefined;
  /** 선택창이 열려 있다(구독을 걸기 전 조회를 기다리는 동안 포함). */
  private pickOpen = false;
  /** 선택창을 연 회차. 열 때와 닫을 때 올라, 지난 회차의 늦은 조회 결과가 적용되지 않게 한다. */
  private pickEpoch = 0;
  private lastList = '';
  /** 웹뷰 세대. 다시 시도(retry)로 웹뷰가 바뀌면 올라가 진행 중이던 조회·확인 결과를 버리게 한다. */
  private gen = 0;
  /** 웹뷰가 알려 온 가장 최근 이동 번호와, 그중 viewer.resolve 확인이 끝난 번호. 보내기는 확인된 이동에서만 열린다. */
  private latestNav = 0;
  private confirmedNav = -1;

  constructor(
    readonly uri: vscode.Uri,
    private readonly panel: vscode.WebviewPanel,
    private readonly extensionUri: vscode.Uri,
    private readonly api: CoreApi,
    private readonly buildPrompt: BuildPrompt,
  ) {
    this.page = uri;
  }

  // 여기서 기다리지 않는다. VS Code는 resolveCustomEditor가 끝나야 웹뷰 다리를 완성하므로,
  // 이 함수 안에서 웹뷰의 첫 메시지를 기다리면 그 메시지가 영영 안 온다(실측). 화면만 띄우고
  // 나가고, 나머지는 출처가 도착했을 때 이어 간다.
  start(): void {
    const webview = this.panel.webview;
    webview.options = { enableScripts: true, localResourceRoots: [assetRootUri(this.extensionUri)] };
    webview.onDidReceiveMessage((msg: FromWebview) => void this.onMessage(msg));
    this.subs.push(
      this.api.on('viewer.fileChanged', ({ viewerId }) => {
        if (viewerId === this.viewerId) this.onFileChange();
      }),
      // core가 다시 떠서 붙으면 그 core의 뷰어는 없다. 처음부터 다시 연다.
      this.api.onConnected((info) => {
        if (info.reconnect && this.started) this.retry();
      }),
    );

    // 1단계 — 기동 화면. iframe도 frame-src도 아직 없다.
    webview.html = buildViewerHtml(this.assets(), webview.cspSource);
  }

  // 웹뷰가 자기 출처를 알려 왔다. 받았다고 답하고 서버를 띄운다. 웹뷰는 답이 올 때까지
  // 다시 말하므로 이 자리는 여러 번 불릴 수 있다 — 첫 번째만 일한다.
  private async onOrigin(origin: string): Promise<void> {
    if (this.started || this.disposed) return;
    this.started = true;
    this.post({ t: 'ack' });
    output.log(`viewer: origin=${origin} uri=${this.uri.fsPath}`);
    if (!origin || origin === 'null') {
      this.setState('serverError', vscode.l10n.t('Couldn’t determine the webview origin.'));
      return;
    }

    const webview = this.panel.webview;
    const target = serveTarget(
      this.uri.fsPath,
      (p) => vscode.workspace.getWorkspaceFolder(vscode.Uri.file(p))?.uri.fsPath,
      fs.realpathSync,
    );
    if (!target) {
      this.setState(
        'serverError',
        vscode.l10n.t('Only files inside the project folder can be opened.'),
      );
      return;
    }
    this.root = target.root;
    this.page = vscode.Uri.file(target.file);

    let opened;
    try {
      opened = await this.api.viewer.open({ root: this.root, file: target.file, webviewOrigin: origin });
    } catch (err) {
      // 화면에는 한 줄만 띄우고 원인은 출력 채널에 남긴다.
      output.error(`viewer: 뷰어 열기 실패 — ${String(err)}`);
      this.setState('serverError', vscode.l10n.t('Couldn’t start the viewer server.'));
      return;
    }
    if (this.disposed) {
      void this.api.viewer.close({ viewerId: opened.viewerId }).catch(() => undefined);
      return;
    }
    this.viewerId = opened.viewerId;

    // 2단계 — 받은 포트만 frame-src에 넣고 iframe을 싣는다.
    webview.html = buildViewerHtml(
      this.assets(),
      webview.cspSource,
      Number(new URL(opened.url).port),
      opened.url,
    );

    output.log(`viewer: ${opened.url}`);
  }

  // 열었던 뷰어를 core에서 닫는다. 이미 없으면 무시한다.
  private closeViewer(): void {
    const viewerId = this.viewerId;
    this.viewerId = undefined;
    if (viewerId) void this.api.viewer.close({ viewerId }).catch(() => undefined);
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.stopPick();
    for (const sub of this.subs) sub.dispose();
    this.subs = [];
    this.closeViewer();
  }

  // 상태 화면의 재시도. 처음부터 다시 건다 — 기동 화면을 새로 넣으면 웹뷰가 자기 출처를 다시
  // 알려 오고 그때 뷰어를 새로 연다.
  private retry(): void {
    if (this.disposed) return;
    this.closeViewer();
    this.started = false;
    // 웹뷰가 새로 뜨므로 옛 웹뷰에 딸린 상태(후보 구독·에이전트 모드·고른 세션·이동 번호)를 모두 버린다.
    this.gen += 1;
    this.stopPick();
    this.agentMode = false;
    this.pendingReload = false;
    this.chosen = '';
    this.sessions = [];
    this.lastList = '';
    this.latestNav = 0;
    this.confirmedNav = -1;
    this.panel.webview.html = buildViewerHtml(this.assets(), this.panel.webview.cspSource);
  }

  private assets(): ViewerAssets {
    const root = assetRootUri(this.extensionUri);
    const uri = (...seg: string[]): string =>
      this.panel.webview.asWebviewUri(vscode.Uri.joinPath(root, ...seg)).toString();
    const kind = vscode.window.activeColorTheme.kind;
    const light =
      kind === vscode.ColorThemeKind.Light || kind === vscode.ColorThemeKind.HighContrastLight;
    return {
      claude: uri('media', 'logos', 'claude.svg'),
      codex: uri('media', 'logos', 'codex.svg'),
      agy: uri('media', 'logos', 'agy.svg'),
      opencode: uri('media', 'logos', 'opencode.svg'),
      hermes: uri('media', 'logos', 'hermes.svg'),
      brand: uri('media', light ? 'mark-light.svg' : 'mark-dark.svg'),
    };
  }

  // ── 메시지 ───────────────────────────────────────────────────────────────

  private async onMessage(msg: FromWebview): Promise<void> {
    switch (msg.t) {
      case 'origin':
        await this.onOrigin(msg.origin ?? '');
        return;
      case 'pageReady':
        await this.onPageReady(msg.url ?? '', typeof msg.nav === 'number' ? msg.nav : 0);
        return;
      case 'chose':
        this.chosen = msg.sessionId ?? '';
        return;
      case 'mode':
        this.agentMode = !!msg.on;
        // 에이전트 모드 동안 미뤄 둔 갱신은 모드를 나갈 때 적용한다(0.8.0 spec/01 §3).
        if (!this.agentMode && this.pendingReload) {
          this.pendingReload = false;
          this.post({ t: 'reload' });
        }
        return;
      case 'pickSession': {
        const gen = this.gen;
        this.pickOpen = true;
        const epoch = ++this.pickEpoch;
        await this.pushSessions(true, epoch);
        // 조회를 기다리는 사이 선택창이 닫혔거나(다시 열렸어도 다른 회차) 웹뷰가 바뀌었으면 구독을 걸지 않는다.
        if (gen !== this.gen || this.disposed || !this.pickOpen || epoch !== this.pickEpoch) return;
        this.pickSub ??= this.api.on('sessions.changed', () => void this.pushSessions(false, epoch));
        return;
      }
      case 'pickerClosed':
        this.stopPick();
        return;
      case 'blocked':
        // 보는 페이지의 링크·양식이 이 뷰어 서버 밖으로 가려 해서 짚기 스크립트가 막았다. 말없이 막으면 눌러도 아무 일이 없는 것으로 보인다.
        void vscode.window.showWarningMessage(
          vscode.l10n.t('Blocked navigation outside the viewer: {0}', String(msg.url ?? '').slice(0, 120)),
        );
        return;
      case 'send':
        await this.send(msg);
        return;
      case 'retry':
        this.retry();
        return;
      default:
        return;
    }
  }

  // 짚기 스크립트가 알려 준 지금 페이지 주소는 core가 실제로 내보낸 HTML일 때만 받는다(0.8.0 spec/04 §1).
  // 이동마다 번호가 붙어 오고, 가장 최근 이동의 확인 결과만 적용한다 — 빠르게 연달아 이동하면 늦게 온
  // 옛 확인 답이 제목·지금 페이지를 되돌리지 못한다. 확인(과 후보 갱신)이 끝나면 웹뷰에 알려 보내기를 연다.
  private async onPageReady(url: string, nav: number): Promise<void> {
    if (this.disposed || !this.viewerId) return;
    const gen = this.gen;
    this.latestNav = nav;
    this.confirmedNav = -1;
    const stale = (): boolean => this.disposed || gen !== this.gen || nav !== this.latestNav;
    let file: string | undefined;
    try {
      file = (await this.api.viewer.resolve({ viewerId: this.viewerId, url: url.split(/[?#]/)[0] })).file;
    } catch {
      file = undefined; // 내보낸 HTML이 아니다(not-found)
    }
    if (stale()) return;
    if (file) {
      this.page = vscode.Uri.file(file);
      this.panel.title = pageTitle(file);
      this.pendingReload = false;
      if (this.chosen) {
        await this.pushSessions(true);
        if (stale()) return;
      }
      this.confirmedNav = nav;
    }
    this.post({ t: 'pageConfirmed', nav, ok: !!file });
  }

  // 고를 수 있는 세션을 웹뷰에 넘긴다. 고르는 화면은 웹뷰가 그린다 — 뷰어는 오른쪽 편집기
  // 그룹에 있는데 IDE 기본 선택창은 창 맨 위에 떠서 눈이 엉뚱한 데로 간다.
  //
  // force가 아니면 목록이 실제로 달라졌을 때만 보낸다. 안 그러면 창이 열려 있는 내내 같은
  // 목록을 다시 그려 선택이 흔들린다.
  private async pushSessions(force: boolean, epoch?: number): Promise<void> {
    if (this.disposed) return;
    const gen = this.gen;
    const sessions = await this.candidates();
    if (this.disposed || gen !== this.gen) return;
    if (epoch !== undefined && epoch !== this.pickEpoch) return;
    this.sessions = sessions;
    if (this.chosen && !this.sessions.some((s) => s.sessionId === this.chosen)) {
      this.chosen = '';
    }
    const list = this.sessions.map((s) => ({ sessionId: s.sessionId, name: s.name, model: s.model }));
    const sig = JSON.stringify(list);
    if (!force && sig === this.lastList) return;
    this.lastList = sig;
    this.post({ t: 'sessions', list });
  }

  private stopPick(): void {
    this.pickOpen = false;
    this.pickEpoch += 1;
    this.pickSub?.dispose();
    this.pickSub = undefined;
  }

  // 후보는 core의 session.list로 센다 — 다른 화면이 연 세션(격리 서브 포함)도 running과 cwd를 갖고 나온다.
  private async candidates(): Promise<ViewerSession[]> {
    const workspaceId = this.api.workspace()?.workspaceId;
    if (!workspaceId) return [];
    let items;
    try {
      items = await this.api.session.list({ workspaceId });
    } catch {
      return [];
    }
    const all = toViewerSessions(items);
    return candidateSessions(all, this.page.fsPath);
  }

  private async send(msg: FromWebview): Promise<void> {
    const req = msg.req;
    const sessionId = msg.sessionId ?? '';
    const el = msg.el;
    if (!sessionId || !isPickedElement(el)) return;
    // 지금 페이지가 확인되기 전(또는 다른 이동의 요소)이면 직전 페이지 경로로 보내게 되므로 막는다.
    if (msg.nav !== this.confirmedNav) {
      this.post({ t: 'sent', req, ok: false, error: vscode.l10n.t('The page is still being checked. Try again in a moment.') });
      return;
    }
    const session = this.sessions.find((s) => s.sessionId === sessionId);
    if (!session || !session.alive) {
      this.post({ t: 'sent', req, ok: false, error: vscode.l10n.t('The session isn’t running.') });
      return;
    }
    // 문서 경로는 고른 세션의 작업 디렉터리 기준이다. 세션마다 답이 다를 수 있어 고른 뒤에 센다.
    const text = this.buildPrompt(docRelativePath(session.cwd, this.page.fsPath), el, msg.note ?? '');
    output.log(`viewer: send → ${sessionId} 줄 ${el.line} (${text.length}자)`);
    // 같은 세션에 연달아 보내는 줄 세우기(400ms 간격)는 core가 한다(spec/03 7.3절).
    let ok = true;
    try {
      await this.api.session.sendPrompt({ sessionId, text });
    } catch {
      ok = false;
    }
    this.post(
      ok
        ? { t: 'sent', req, ok: true }
        : { t: 'sent', req, ok: false, error: vscode.l10n.t('Couldn’t send to the session.') },
    );
  }

  private onFileChange(): void {
    // 바뀐 것이 문서 자신의 사라짐일 수 있다. 그때 다시 그리라고 하면 iframe에 404가 뜬다.
    if (!fs.existsSync(this.page.fsPath)) {
      this.setState('missing', pageTitle(this.page.fsPath));
      return;
    }
    if (this.agentMode) {
      // 사용자가 페이지를 조작해 만든 상태 위에서 짚는 중이다. 지금 다시 그리면 그 상태와 쓰던
      // 글, 짚은 요소가 함께 사라진다.
      this.pendingReload = true;
      this.post({ t: 'stale' });
      return;
    }
    this.post({ t: 'reload' });
  }

  private setState(state: ViewerState, detail?: string): void {
    this.post({ t: 'state', state, detail });
  }

  private post(msg: unknown): void {
    if (!this.disposed) void this.panel.webview.postMessage(msg);
  }
}

// ── 화면 ───────────────────────────────────────────────────────────────────
//
// 그리기를 수명 밖으로 뺀 이유는 검사다. 웹뷰 스크립트는 템플릿 문자열 안이라 tsc가 안 보므로
// 렌더된 HTML을 뽑아 파서에 태워야 하는데, 그러려면 패널 없이 부를 수 있어야 한다.
//
// port가 없으면 1단계(기동 화면), 있으면 2단계(iframe)다.
export function buildViewerHtml(
  assets: ViewerAssets,
  cspSource: string,
  port?: number,
  src = '',
): string {
  const nonce = getNonce();
  const frameSrc = port ? ` frame-src http://127.0.0.1:${port};` : '';
  const text = {
    agent: vscode.l10n.t('Agent mode'),
    noSession: vscode.l10n.t('No running sessions'),
    noSessionHere: vscode.l10n.t('No running sessions in this folder'),
    pick: vscode.l10n.t('Select a session'),
    note: vscode.l10n.t('Describe the change'),
    info: vscode.l10n.t('Element info'),
    send: vscode.l10n.t('Send'),
    fresh: vscode.l10n.t('New version available'),
    loading: vscode.l10n.t('Loading'),
    missing: vscode.l10n.t('File not found: {0}'),
    retry: vscode.l10n.t('Retry'),
    close: vscode.l10n.t('Close'),
    line: vscode.l10n.t('Line'),
    ancestor: vscode.l10n.t('(ancestor)'),
    noBridge: vscode.l10n.t('Couldn’t connect the viewer to the extension.'),
    back: vscode.l10n.t('Back'),
    fwd: vscode.l10n.t('Forward'),
    reload: vscode.l10n.t('Reload'),
    zoomOut: vscode.l10n.t('Zoom out'),
    zoomIn: vscode.l10n.t('Zoom in'),
    zoom: vscode.l10n.t('Enter zoom level'),
    preview: vscode.l10n.t('Preview'),
  };
  return /*html*/ `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8"/>
<meta http-equiv="Content-Security-Policy"
  content="default-src 'none'; style-src 'nonce-${nonce}'; script-src 'nonce-${nonce}'; img-src ${cspSource};${frameSrc}">
<style nonce="${nonce}">
  :root{
    --ed: var(--vscode-editor-background);
    --widget: var(--vscode-editorWidget-background);
    --wborder: var(--vscode-widget-border, rgba(128,128,128,.35));
    --fg: var(--vscode-foreground);
    --dim: var(--vscode-descriptionForeground);
    --input: var(--vscode-input-background);
    --iborder: var(--vscode-input-border, transparent);
    --btn: var(--vscode-button-background);
    --btnfg: var(--vscode-button-foreground);
    --sbtn: var(--vscode-button-secondaryBackground);
    --sbtnfg: var(--vscode-button-secondaryForeground);
    --hover: var(--vscode-list-hoverBackground);
    --sel: var(--vscode-list-activeSelectionBackground);
    --selfg: var(--vscode-list-activeSelectionForeground);
    --focus: var(--vscode-focusBorder);
    --err: var(--vscode-errorForeground);
    --ok: var(--vscode-testing-iconPassed, #73c991);
    --pborder: var(--vscode-panel-border, rgba(128,128,128,.25));
    --tbhover: var(--vscode-toolbar-hoverBackground);
    --pick: #ff8c00;
  }
  *{margin:0;padding:0;box-sizing:border-box}
  html,body{height:100%}
  body{display:flex;flex-direction:column;background:var(--ed);color:var(--fg);
    font-family:var(--vscode-font-family);font-size:13px}
  [hidden]{display:none !important}

  #stage{position:relative;flex:1 1 auto;min-height:0;overflow:hidden}
  #frame{width:100%;height:100%;border:0;display:block;background:#fff;transform-origin:0 0}

  /* ── 하단 바 ── */
  #bar{display:flex;align-items:center;gap:9px;height:30px;padding:0 10px;
    border-top:1px solid var(--pborder);flex-shrink:0;white-space:nowrap}
  #bar.lock #sw,#bar.lock #lab{opacity:.55}
  .nav,.zoom{display:inline-flex;align-items:center;gap:1px;flex-shrink:0}
  .nav{margin-right:3px}
  .ib{width:20px;height:20px;display:inline-flex;align-items:center;justify-content:center;
    border-radius:4px;color:var(--fg);cursor:pointer}
  .ib svg{width:14px;height:14px;display:block}
  .ib:not(.dis):hover{background:var(--tbhover)}
  .ib.dis,#pct.dis{opacity:.4;cursor:default}
  #pct{font-size:11px;color:var(--fg);min-width:38px;text-align:center;padding:0 3px;
    height:18px;line-height:16px;border:1px solid transparent;border-radius:3px;
    font-variant-numeric:tabular-nums;cursor:pointer}
  #pct.edit{background:var(--input);border-color:var(--focus);text-align:left;cursor:text}
  #pct.edit input{width:30px;border:0;outline:none;background:transparent;color:var(--fg);
    font:inherit;padding:0;margin:0}
  #sw{width:26px;height:14px;border-radius:999px;background:var(--input);
    border:1px solid var(--iborder);position:relative;flex-shrink:0;cursor:pointer}
  #sw i{position:absolute;top:1px;left:1px;width:10px;height:10px;border-radius:999px;
    background:var(--dim)}
  #sw.on{background:var(--btn);border-color:var(--btn)}
  #sw.on i{left:13px;background:var(--btnfg)}
  #bar.lock #sw{cursor:default}
  #lab{font-size:11.5px;color:var(--dim);flex-shrink:0}
  #bar.on #lab{color:var(--fg)}
  #bar.narrow #lab{display:none}
  #bar.narrower #fresh b{display:none}
  #sp{flex:1}
  #fresh{display:inline-flex;align-items:center;gap:4px;font-size:11px;color:var(--ok);flex-shrink:0}
  #fresh b{font-weight:400}
  #why{font-size:11px;color:var(--dim);min-width:0;overflow:hidden;text-overflow:ellipsis}
  #sess{display:inline-flex;align-items:center;gap:5px;font-size:11.5px;color:var(--fg);min-width:0}
  #sess img{width:10.5px;height:10.5px;display:block;flex-shrink:0}
  #sess b{font-weight:400;min-width:0;overflow:hidden;text-overflow:ellipsis}
  #bar:not(.on) #sess{color:var(--dim);opacity:.75}

  /* ── 세션 선택 ── */
  #scrim{position:absolute;inset:0;background:rgba(0,0,0,.45);z-index:4;
    display:flex;align-items:center;justify-content:center}
  #modal{width:300px;max-width:90%;background:var(--widget);border:1px solid var(--wborder);
    border-radius:6px;box-shadow:0 8px 24px rgba(0,0,0,.5);overflow:hidden}
  #modal .hd{font-size:10px;line-height:1;letter-spacing:.06em;text-transform:uppercase;
    color:var(--dim);padding:6px 12px 5px;border-bottom:1px solid var(--wborder)}
  #list{padding:4px 0;max-height:240px;overflow-y:auto}
  #none{padding:12px;font-size:11.5px;color:var(--dim)}
  .opt{display:flex;align-items:center;gap:8px;padding:7px 12px;cursor:pointer}
  .opt:hover{background:var(--hover)}
  .opt.sel{background:var(--sel);color:var(--selfg)}
  .opt img{width:11px;height:11px;flex-shrink:0;display:block}
  .opt .nm{font-size:12.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  .opt .sub{margin-left:auto;font-size:11px;color:var(--dim);white-space:nowrap}

  /* ── 인라인 패널 ── */
  #panel{position:absolute;z-index:3;width:296px;background:var(--widget);
    border:1px solid var(--wborder);border-radius:6px;box-shadow:0 6px 18px rgba(0,0,0,.45)}
  #nub{position:absolute;top:-5px;left:22px;width:8px;height:8px;background:var(--widget);
    border-left:1px solid var(--wborder);border-top:1px solid var(--wborder);transform:rotate(45deg)}
  #who{display:flex;align-items:center;gap:6px;padding:8px 9px 7px;position:relative}
  #who img{width:11px;height:11px;display:block;flex-shrink:0}
  #whoname{font-size:12px;color:var(--fg)}
  /* ▸·▾ 문자는 글자 상자 안에서 아래로 치우쳐 그려진다. 상자를 가운데 놓아도 잉크가 안 맞아
     테두리로 직접 그린다 — 도형이 상자를 꽉 채우므로 중앙이 정확하다 */
  .cv{display:inline-flex;align-items:center;justify-content:center;width:12px;height:12px;
    flex-shrink:0;color:var(--dim)}
  .cv::before{content:'';display:block;border-style:solid;border-color:transparent}
  .cv.down::before{border-width:3.5px 3px 0 3px;border-top-color:currentColor}
  .cv.right::before{border-width:3px 0 3px 3.5px;border-left-color:currentColor}
  #more.open .cv.right::before{border-width:3.5px 3px 0 3px;border-top-color:currentColor;
    border-left-color:transparent}
  #who .sp{flex:1}
  #pickbtn{display:inline-flex;align-items:center;gap:6px;cursor:pointer}
  #x{width:18px;height:18px;display:inline-flex;align-items:center;justify-content:center;
    border-radius:3px;color:var(--dim);font-size:12px;cursor:pointer}
  #x:hover{background:var(--hover);color:var(--fg)}
  /* 폭은 가장 긴 세션 이름이 정한다. 고정값이면 짧은 이름에선 허전하고 긴 이름은 잘린다 */
  #drop{position:absolute;top:27px;left:8px;width:max-content;min-width:140px;max-width:260px;
    background:var(--widget);border:1px solid var(--wborder);border-radius:5px;
    box-shadow:0 6px 18px rgba(0,0,0,.5);padding:3px 0;z-index:5}
  #drop .opt{padding:5px 10px}
  #drop .nm{overflow:visible;text-overflow:clip}
  #note{display:block;width:calc(100% - 18px);margin:0 9px;min-height:54px;resize:none;
    background:var(--input);border:1px solid var(--iborder);border-radius:3px;padding:6px 7px;
    font-family:inherit;font-size:12px;color:var(--vscode-input-foreground)}
  #note:focus{outline:none;border-color:var(--focus)}
  #foot{display:flex;align-items:center;gap:8px;padding:8px 9px 9px}
  #foot .sp{flex:1}
  #send{flex-shrink:0}
  #more{display:inline-flex;align-items:center;gap:5px;min-width:0;font-size:11px;
    color:var(--dim);cursor:pointer;white-space:nowrap}
  #mlabel{flex-shrink:0}
  #sep{width:1px;height:9px;background:currentColor;opacity:.4;flex-shrink:0}
  #more.open #sep,#more.open #brief{display:none}
  #brief{font-weight:400;font-family:var(--vscode-editor-font-family);font-size:10.5px;
    min-width:0;overflow:hidden;text-overflow:ellipsis}
  #detail{margin:0 9px 9px;padding:7px 8px;background:var(--input);border-radius:3px;
    font-family:var(--vscode-editor-font-family);font-size:10.5px;line-height:1.65;
    color:var(--dim);white-space:pre-wrap;word-break:break-all}
  #warn{margin:0 9px 9px;font-size:11px;color:var(--err)}
  .btn{font-size:11.5px;line-height:1.45;padding:1.5px 10px;border:0;border-radius:3px;
    font-family:inherit;background:var(--btn);color:var(--btnfg);cursor:pointer}
  .btn.sec{background:var(--sbtn);color:var(--sbtnfg)}
  .btn:disabled{opacity:.5;cursor:default}

  /* ── 상태 화면 ── */
  #state{position:absolute;inset:0;z-index:2;background:var(--ed);display:flex;
    flex-direction:column;align-items:center;justify-content:center;gap:7px;padding:22px;
    text-align:center}
  #state img{width:38px;height:38px;display:block;margin-bottom:3px}
  #state .bname{font-size:11.5px;font-weight:700;color:var(--fg);letter-spacing:.01em}
  #msg{font-size:11.5px;color:var(--dim);max-width:280px;margin-top:2px}
  #load{font-size:11px;color:var(--dim)}
  /* 셋이 같은 1.2초 타임라인을 공유한다. 33%에 둘째, 66%에 셋째가 켜지고 한 바퀴 끝에 하나로 돌아간다 */
  #load i{font-style:normal;animation:1.2s infinite}
  #load i:nth-child(1){animation-name:d1}
  #load i:nth-child(2){animation-name:d2}
  #load i:nth-child(3){animation-name:d3}
  @keyframes d1{0%,100%{opacity:1}}
  @keyframes d2{0%,32.9%{opacity:0}33%,100%{opacity:1}}
  @keyframes d3{0%,65.9%{opacity:0}66%,100%{opacity:1}}
</style>
</head>
<body>
<div id="stage">
  ${port ? `<iframe id="frame" src="${src}" title="${escapeHtml(text.preview)}"></iframe>` : ''}

  <div id="state">
    <img src="${assets.brand}" alt=""/>
    <div class="bname">Ergane</div>
    <div id="load">${escapeHtml(text.loading)}<i>.</i><i>.</i><i>.</i></div>
    <div id="msg" hidden></div>
    <button id="again" class="btn sec" hidden>${escapeHtml(text.retry)}</button>
  </div>

  <div id="panel" hidden>
    <div id="nub"></div>
    <div id="who">
      <span id="pickbtn"><img id="wholog" src="${assets.claude}" alt=""/><span id="whoname"></span><span class="cv down"></span></span>
      <span class="sp"></span>
      <span id="x" title="${escapeHtml(text.close)}">&#10005;</span>
      <div id="drop" hidden></div>
    </div>
    <textarea id="note" placeholder="${escapeHtml(text.note)}"></textarea>
    <div id="foot">
      <span id="more"><span class="cv right"></span><span id="mlabel">${escapeHtml(text.info)}</span><span id="sep"></span><b id="brief"></b></span>
      <span class="sp"></span>
      <button id="send" class="btn">${escapeHtml(text.send)}</button>
    </div>
    <div id="detail" hidden></div>
    <div id="warn" hidden></div>
  </div>

  <div id="scrim" hidden>
    <div id="modal">
      <div class="hd">${escapeHtml(text.pick)}</div>
      <div id="list"></div>
      <div id="none" hidden>${escapeHtml(text.noSessionHere)}</div>
    </div>
  </div>
</div>

<div id="bar" class="lock">
  <span class="nav">
    <span id="back" class="ib dis" title="${escapeHtml(text.back)}"><svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M10 3.5 5.5 8l4.5 4.5"/></svg></span>
    <span id="fwd" class="ib dis" title="${escapeHtml(text.fwd)}"><svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M6 3.5 10.5 8 6 12.5"/></svg></span>
    <span id="reload" class="ib dis" title="${escapeHtml(text.reload)}"><svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M12.6 9.2A4.8 4.8 0 1 1 11.4 4.4"/><path d="M12.2 2.4v2.6H9.6"/></svg></span>
  </span>
  <span id="sw" title="${escapeHtml(text.agent)}"><i></i></span><span id="lab">${escapeHtml(text.agent)}</span>
  <span id="sp"></span>
  <span id="why" hidden></span>
  <span id="fresh" title="${escapeHtml(text.fresh)}" hidden>&#10003; <b>${escapeHtml(text.fresh)}</b></span>
  <span id="sess" hidden><img alt=""/><b></b></span>
  <span class="zoom">
    <span id="zout" class="ib dis" title="${escapeHtml(text.zoomOut)}"><svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M4 8h8"/></svg></span>
    <span id="pct" class="dis" title="${escapeHtml(text.zoom)}">100%</span>
    <span id="zin" class="ib dis" title="${escapeHtml(text.zoomIn)}"><svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M4 8h8M8 4v8"/></svg></span>
  </span>
</div>

<script nonce="${nonce}">
const vs = acquireVsCodeApi();
const SERVER_ORIGIN = ${port ? JSON.stringify(`http://127.0.0.1:${port}`) : "''"};
const TEXT = ${JSON.stringify(text)};
const LOGO = ${JSON.stringify({ claude: assets.claude, codex: assets.codex, agy: assets.agy, opencode: assets.opencode, hermes: assets.hermes })};

const $ = (id) => document.getElementById(id);
const state = $('state'), load = $('load'), msg = $('msg'), again = $('again');

const showState = (line, retry) => {
  state.hidden = false;
  load.hidden = !!line;
  msg.hidden = !line;
  msg.textContent = line || '';
  again.hidden = !retry;
};
again.addEventListener('click', () => vs.postMessage({ t: 'retry' }));

if (!SERVER_ORIGIN) {
  // 1단계 — 출처를 알려주는 API가 없어 웹뷰가 자기 출처를 직접 보고한다.
  let acked = false, tries = 0;
  window.addEventListener('message', (e) => {
    // 익스텐션이 웹뷰로 보낸 것은 웹뷰 자기 출처로 온다(VS Code는 window.parent를 자기 자신으로 바꿔 두므로 발신 창으로는 못 가른다).
    if (e.origin !== window.origin) return;
    const d = e.data || {};
    if (d.t === 'ack') { acked = true; return; }
    if (d.t === 'state') showState(d.detail || '', d.state === 'serverError');
  });
  // 뜨자마자 보낸 메시지는 익스텐션 쪽 다리가 아직 안 걸려 있으면 사라진다. 받았다는 답이
  // 올 때까지 다시 말한다.
  const announce = () => {
    if (acked) return;
    tries += 1;
    if (tries > 40) { showState(TEXT.noBridge, false); return; }
    vs.postMessage({ t: 'origin', origin: window.origin });
    setTimeout(announce, 250);
  };
  announce();
} else {
  const navStep = (${navStep.toString()});
  const navCan = (${navCan.toString()});
  const zoomStep = (${zoomStep.toString()});
  const parseZoom = (${parseZoom.toString()});

  const stage = $('stage'), frame = $('frame'), bar = $('bar'), sw = $('sw');
  const back = $('back'), fwd = $('fwd'), reload = $('reload');
  const zout = $('zout'), pct = $('pct'), zin = $('zin');
  const why = $('why'), fresh = $('fresh'), sess = $('sess');
  const panel = $('panel'), drop = $('drop'), pickbtn = $('pickbtn');
  const wholog = $('wholog'), whoname = $('whoname'), x = $('x');
  const note = $('note'), more = $('more'), brief = $('brief'), detail = $('detail');
  const warn = $('warn'), send = $('send');
  const scrim = $('scrim'), list = $('list'), none = $('none');

  // 세션 이름이 이 폭(px)보다 좁아지면 바가 모자란 것으로 본다. 한글 서너 자가 남는 폭이다.
  const SESS_MIN = 48;
  let nav = { stack: [], idx: -1, off: false, expect: null };
  let z = 100;
  let ready = false;          // 짚기 스크립트가 떴고 호스트가 그 페이지를 확인했다
  let reqSeq = 0, pendingReq = 0; // 보내기 요청 번호와 답을 기다리는 번호
  let navSeq = 0;             // 페이지 이동 번호(짚기 스크립트가 ready를 알릴 때마다 오른다)
  let gotReady = false;       // 이번 페이지 이동에서 준비 신호를 받았나
  let offTimer = 0;
  let pageState = 'loading';  // '' | 'loading' | 'missing' | 'serverError'
  let agent = false;
  let picked = null;          // { el, rect, nav } — nav는 짚은 때의 이동 번호
  let sessions = [];
  let sessionId = '';
  let picker = '';            // '' | 'modal' | 'drop' — 무엇이 열려 있나

  const toFrame = (m) => { if (frame.contentWindow) frame.contentWindow.postMessage(m, SERVER_ORIGIN); };
  const logoOf = (model) => LOGO[model] || LOGO.claude;

  // 좁으면 세션 이름이 먼저 말줄임으로 줄고, 이름이 거의 안 남으면 모드 글자를, 그래도 모자라면
  // '새 버전 있음' 글자를 숨긴다(0.8.0 spec/04 §5). 세션 이름은 폭 0까지 줄어들어 넘침으로는
  // 안 잡히므로 남은 폭도 함께 본다.
  const sessName = sess.querySelector('b');
  const squeezed = () =>
    bar.scrollWidth > bar.clientWidth || (!sess.hidden && sessName.clientWidth < SESS_MIN);
  const fitBar = () => {
    bar.classList.remove('narrow', 'narrower');
    if (squeezed()) bar.classList.add('narrow');
    if (squeezed()) bar.classList.add('narrower');
  };

  const drawBar = () => {
    const can = navCan(nav);
    const live = state.hidden;
    const lockNav = !panel.hidden;
    back.classList.toggle('dis', lockNav || !can.back || (!live && pageState !== 'missing'));
    fwd.classList.toggle('dis', !live || lockNav || !can.fwd);
    reload.classList.toggle('dis', !live || lockNav || nav.off || !ready);
    zout.classList.toggle('dis', !live || z <= 25);
    pct.classList.toggle('dis', !live);
    zin.classList.toggle('dis', !live || z >= 200);
    if (!pct.classList.contains('edit')) pct.textContent = z + '%';
    pct.title = Math.round(stage.clientWidth * 100 / z) + 'px';
  };

  const step = (ev) => {
    const r = navStep(nav, ev);
    nav = r.s;
    if (r.replace && frame.contentWindow) {
      gotReady = false;
      clearTimeout(offTimer);
      frame.contentWindow.location.replace(SERVER_ORIGIN + r.replace);
    }
    if (r.scrollTo !== undefined) {
      toFrame({ ab: 'scroll', y: r.scrollTo });
    }
    drawBar();
  };

  const setZoom = (next) => {
    z = next;
    frame.style.width = 10000 / z + '%';
    frame.style.height = 10000 / z + '%';
    frame.style.transform = 'scale(' + z / 100 + ')';
    if (!panel.hidden && picked) place(picked.rect);
    drawBar();
  };

  // 페이지가 떴으면 기동 화면을 걷는다. 짚기 스크립트가 안 와도 읽기는 돼야 한다 —
  // 이미지·404처럼 준비 신호가 끝내 안 오면 off 상태로 넘겨 뒤로만 열어 둔다.
  frame.addEventListener('load', () => {
    state.hidden = true;
    pageState = '';
    drawBar();
    clearTimeout(offTimer);
    offTimer = setTimeout(() => {
      if (!gotReady) {
        ready = false;
        if (agent) setMode(false);
        bar.classList.add('lock');
        step({ k: 'off' });
      }
    }, 150);
  });

  const ro = new ResizeObserver(() => { fitBar(); drawBar(); });
  ro.observe(bar);
  ro.observe(stage);

  const drawSess = () => {
    const s = sessions.find((v) => v.sessionId === sessionId);
    sess.hidden = !s;
    if (s) {
      sess.querySelector('img').src = logoOf(s.model);
      sess.querySelector('b').textContent = s.name;
      wholog.src = logoOf(s.model);
      whoname.textContent = s.name;
    }
    fitBar();
  };

  const setPanel = (open) => {
    panel.hidden = !open;
    if (!open) {
      picked = null; pendingReq = 0; note.value = ''; warn.hidden = true; closePicker();
      detail.hidden = true; more.classList.remove('open');
      send.disabled = false;
      if (agent) toFrame({ ab: 'mode', mode: 'agent' }); // 짚은 요소의 테두리를 지운다
    }
    drawBar();
  };

  const setMode = (on) => {
    agent = on;
    sw.classList.toggle('on', on);
    bar.classList.toggle('on', on);
    toFrame({ ab: 'mode', mode: on ? 'agent' : 'read' });
    vs.postMessage({ t: 'mode', on: on });
    if (!on) setPanel(false);
  };

  // 안쪽이 준 좌표는 iframe 뷰포트 기준이다. 배율을 곱해 웹뷰 좌표로 옮기고,
  // 패널이 웹뷰 밖으로 나가면 안쪽으로 당긴다 — 패널은 항상 온전히 보여야 한다.
  const place = (rect) => {
    const box = frame.getBoundingClientRect();
    const sb = stage.getBoundingClientRect();
    const w = panel.offsetWidth || 296, h = panel.offsetHeight || 170;
    const k = z / 100;
    let px = box.left - sb.left + rect.x * k;
    let py = box.top - sb.top + (rect.y + rect.h) * k + 6;
    px = Math.max(4, Math.min(px, sb.width - w - 4));
    py = Math.max(4, Math.min(py, sb.height - h - 4));
    panel.style.left = px + 'px';
    panel.style.top = py + 'px';
  };

  const row = (s, into, withModel, onPick) => {
    const el = document.createElement('div');
    el.className = 'opt' + (s.sessionId === sessionId ? ' sel' : '');
    const img = document.createElement('img'); img.src = logoOf(s.model); el.appendChild(img);
    const nm = document.createElement('span'); nm.className = 'nm'; nm.textContent = s.name;
    el.appendChild(nm);
    if (withModel) {
      const sub = document.createElement('span'); sub.className = 'sub'; sub.textContent = s.model;
      el.appendChild(sub);
    }
    el.addEventListener('click', () => onPick(s));
    into.appendChild(el);
  };

  // 목록은 창이 열려 있는 동안 익스텐션이 계속 밀어 준다. 다른 탭에서 세션이 생기거나
  // 닫히면 창을 닫았다 열지 않아도 따라온다.
  const openPicker = (which) => {
    picker = which;
    vs.postMessage({ t: 'pickSession' });
  };
  const closePicker = () => {
    if (!picker) return;
    picker = '';
    scrim.hidden = true;
    drop.hidden = true;
    vs.postMessage({ t: 'pickerClosed' });
  };
  const drawPicker = () => {
    list.innerHTML = '';
    drop.innerHTML = '';
    for (const s of sessions) {
      row(s, list, true, (v) => {
        sessionId = v.sessionId;
        vs.postMessage({ t: 'chose', sessionId: sessionId });
        drawSess();
        closePicker();
        setMode(true);
      });
      row(s, drop, false, (v) => {
        sessionId = v.sessionId;
        vs.postMessage({ t: 'chose', sessionId: sessionId });
        drawSess();
        closePicker();
      });
    }
    const empty = sessions.length === 0;
    none.hidden = !empty;
    why.hidden = !empty;
    why.textContent = empty ? TEXT.noSession : '';
    bar.classList.toggle('lock', empty || !ready || !state.hidden);
    scrim.hidden = picker !== 'modal';
    drop.hidden = picker !== 'drop';
    fitBar();
  };

  back.addEventListener('click', () => {
    if (back.classList.contains('dis')) return;
    step({ k: 'go', dir: -1 });
  });
  fwd.addEventListener('click', () => {
    if (fwd.classList.contains('dis')) return;
    step({ k: 'go', dir: 1 });
  });
  reload.addEventListener('click', () => {
    if (reload.classList.contains('dis')) return;
    fresh.hidden = true;
    fitBar();
    toFrame({ ab: 'reload' });
  });
  zout.addEventListener('click', () => {
    if (zout.classList.contains('dis')) return;
    setZoom(zoomStep(z, -1));
  });
  zin.addEventListener('click', () => {
    if (zin.classList.contains('dis')) return;
    setZoom(zoomStep(z, 1));
  });
  pct.addEventListener('click', () => {
    if (pct.classList.contains('dis') || pct.classList.contains('edit')) return;
    pct.classList.add('edit');
    pct.textContent = '';
    const inp = document.createElement('input');
    inp.type = 'text';
    inp.value = String(z);
    pct.appendChild(inp);
    inp.focus();
    inp.select();
    let done = false;
    const finish = (apply) => {
      if (done) return;
      done = true;
      pct.classList.remove('edit');
      const next = apply ? parseZoom(inp.value) : null;
      if (next !== null) setZoom(next);
      else pct.textContent = z + '%';
    };
    inp.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); finish(false); }
      else if (e.key === 'Enter') { e.preventDefault(); finish(true); }
    });
    inp.addEventListener('blur', () => finish(false));
  });

  sw.addEventListener('click', () => {
    if (!ready || bar.classList.contains('lock')) return;
    if (agent) { setMode(false); return; }
    if (sessionId) { setMode(true); return; }
    openPicker('modal');
  });
  pickbtn.addEventListener('click', (e) => {
    e.stopPropagation();
    if (picker === 'drop') closePicker();
    else openPicker('drop');
  });
  x.addEventListener('click', () => setPanel(false));
  more.addEventListener('click', () => {
    detail.hidden = !detail.hidden;
    more.classList.toggle('open', !detail.hidden);
  });
  send.addEventListener('click', () => {
    if (!picked || !sessionId || send.disabled) return;
    // 답이 올 때까지 잠근다. 엔터와 클릭이 겹치면 같은 요소가 두 번 간다.
    send.disabled = true;
    pendingReq = ++reqSeq;
    vs.postMessage({ t: 'send', req: pendingReq, sessionId: sessionId, el: picked.el, note: note.value, nav: picked.nav });
  });
  note.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send.click(); }
  });
  scrim.addEventListener('click', (e) => { if (e.target === scrim) closePicker(); });
  document.addEventListener('click', (e) => {
    if (picker === 'drop' && !drop.contains(e.target) && !pickbtn.contains(e.target)) closePicker();
    if (!panel.hidden && !panel.contains(e.target) && e.target !== sw) setPanel(false);
  });
  // Esc는 한 번에 한 겹만 닫는다 — 선택 창, 패널, 에이전트 모드 순(0.8.0 spec/01 §2). 페이지 안의
  // Esc는 짚기 스크립트가 넘겨 같은 자리로 온다. 입력칸의 Esc도 여기서만 처리한다 — 입력칸이
  // 따로 패널을 접으면 같은 키가 올라와 모드까지 끈다.
  const escape = () => {
    if (picker) closePicker();
    else if (!panel.hidden) setPanel(false);
    else if (agent) setMode(false);
  };
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') escape();
  });

  // 보는 HTML은 에이전트가 만든 임의 페이지다. 누가 보냈는지는 발신 창으로 가른다 — 익스텐션 쪽은 웹뷰를
  // 품은 부모 창, 안쪽은 우리 iframe(그 출처가 서버 출처일 때)뿐이다. 그 밖(페이지 안의 다른 프레임 등)은 버린다.
  const num = (v) => typeof v === 'number' && isFinite(v);
  const isRect = (r) => !!r && typeof r === 'object' && num(r.x) && num(r.y) && num(r.w) && num(r.h);
  const isEl = (el) => !!el && typeof el === 'object' && Number.isInteger(el.line) && el.line >= 0 &&
    typeof el.lineIsAncestor === 'boolean' && typeof el.selector === 'string' &&
    typeof el.tag === 'string' && typeof el.text === 'string';
  window.addEventListener('message', (e) => {
    if (e.source !== frame.contentWindow) {
      // 익스텐션이 보낸 것 — 웹뷰 자기 출처에서 온 것만 받는다. 서버 출처(보는 페이지)나 그 밖의 출처는 버린다.
      if (e.origin !== window.origin) return;
      const d = e.data || {};
      if (d.t === 'state') {
        pageState = d.state || '';
        if (agent) setMode(false);
        bar.classList.add('lock');
        if (d.state === 'missing') showState(TEXT.missing.replace('{0}', d.detail || ''), false);
        else if (d.state === 'serverError') showState(d.detail || '', true);
        drawBar();
      } else if (d.t === 'pageConfirmed') {
        // 가장 최근 이동에 대한 확인만 받는다. 확인된 페이지에서만 보내기를 연다.
        if (d.nav !== navSeq) return;
        if (d.ok) {
          ready = true;
          bar.classList.remove('lock');
          drawSess();
        }
        drawBar();
        fitBar();
      } else if (d.t === 'sessions') {
        sessions = Array.isArray(d.list) ? d.list : [];
        // 고른 세션이 목록에서 사라졌다(탭이 닫혔다). 보낼 곳이 없으므로 읽기로 돌아간다.
        if (sessionId && !sessions.some((v) => v.sessionId === sessionId)) {
          sessionId = '';
          drawSess();
          if (agent) setMode(false);
        }
        drawPicker();
      } else if (d.t === 'reload') {
        fresh.hidden = true;
        fitBar();
        toFrame({ ab: 'reload' });
      } else if (d.t === 'stale') {
        fresh.hidden = false;
        fitBar();
      } else if (d.t === 'sent') {
        // 지금 패널이 보낸 요청의 답만 적용한다 — 이동 뒤 새 요소에 쓰는 중 도착한 옛 답이 패널을 닫지 못하게.
        if (!d.req || d.req !== pendingReq) return;
        pendingReq = 0;
        send.disabled = false;
        if (d.ok) setPanel(false);
        else { warn.textContent = d.error || ''; warn.hidden = false; }
      }
      return;
    }
    // 안쪽(iframe)에서 온 것.
    if (e.origin !== SERVER_ORIGIN) return;
    const d = e.data || {};
    if (d.ab === 'ready') {
      gotReady = true;
      clearTimeout(offTimer);
      // 호스트가 이 페이지를 viewer.resolve로 확인할 때까지 보내기를 닫아 둔다(pageConfirmed가 연다).
      ready = false;
      navSeq += 1;
      setPanel(false); // 옛 페이지에서 짚은 요소는 새 페이지로 보내지 않는다
      state.hidden = true;
      pageState = '';
      fresh.hidden = true;
      why.hidden = true;
      bar.classList.add('lock');
      vs.postMessage({ t: 'pageReady', url: typeof d.url === 'string' ? d.url : '', nav: navSeq });
      step({ k: 'at', url: typeof d.url === 'string' ? d.url : '', full: true });
      fitBar();
      // 다시 그린 페이지 안의 스크립트는 읽기 모드로 시작한다. 밖이 에이전트 모드면 다시
      // 말해 줘야 한다 — 안 하면 모드는 켜져 보이는데 오버레이가 안 뜬다.
      if (agent) toFrame({ ab: 'mode', mode: 'agent' });
    } else if (d.ab === 'blocked') {
      vs.postMessage({ t: 'blocked', url: typeof d.url === 'string' ? d.url : '' });
    } else if (d.ab === 'hash') {
      step({ k: 'at', url: typeof d.url === 'string' ? d.url : '', full: false });
    } else if (d.ab === 'leave') {
      gotReady = false;
      clearTimeout(offTimer);
      ready = false;
      setPanel(false); // 이동이 시작되면 열려 있던 요소 패널과 짚은 요소를 버린다
      step({ k: 'leave', y: typeof d.y === 'number' ? d.y : 0 });
    } else if (d.ab === 'pick') {
      // 요소 선택은 에이전트 모드이고 호스트가 이 페이지를 확인한 뒤에만 받는다(spec/02 5.2절).
      if (!agent || !ready) return;
      if (!isEl(d.el) || !isRect(d.rect)) return;
      picked = { el: d.el, rect: d.rect, nav: navSeq };
      // 패널이 열린 채 다시 짚으면 앞 요소의 보내기 답을 기다리지 않는다 — 늦게 온 그 답이 새 패널을 닫지 못하게.
      pendingReq = 0;
      send.disabled = false;
      brief.textContent = TEXT.line + ' ' + d.el.line;
      detail.textContent = [
        TEXT.line + ' ' + d.el.line + (d.el.lineIsAncestor ? ' ' + TEXT.ancestor : ''),
        d.el.selector,
        d.el.tag,
      ].join('\\n');
      warn.hidden = true;
      setPanel(true);
      place(d.rect);
      note.focus();
    } else if (d.ab === 'rect') {
      if (!agent || !ready || !isRect(d.rect)) return;
      if (!panel.hidden) {
        if (picked) picked.rect = d.rect;
        place(d.rect);
      }
    } else if (d.ab === 'escape') {
      escape();
    }
  });
}
</script>
</body>
</html>`;
}

function getNonce(): string {
  return randomBytes(16).toString('base64');
}

// 웹뷰 HTML 템플릿에 끼워 넣는 표시값은 모두 이 함수를 거친다. 지금 넣는 것은 우리 번들의
// 문구뿐이지만, 값의 출처가 바뀌어도 안전하도록 방어 계층을 유지한다.
function escapeHtml(s: string): string {
  return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}
