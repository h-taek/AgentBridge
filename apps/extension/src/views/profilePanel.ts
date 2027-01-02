import * as vscode from 'vscode';
import { dirname } from 'path';
import { path } from '@ergane/ui/platform';
import type { MemoryEntry, MemoryScope } from '@ergane/ui/protocol';
import type { CoreApi } from '../core/coreApi';
import * as output from '../log/output';
import { toMemoryRow, orderMemoryRows, isProfileDocPath } from './memoryPanelModel';

// 장기 기억 뷰 (0.11.0 spec/02 §2). 기억 목록을 고정·유형으로 묶어 보이고, 더블클릭으로 파일을
// 열어 고치며, 고정을 토글한다. 기억은 두 자리로 갈린다 — 전역은 모든 워크스페이스가 공유하는
// default 프로필이고, 프로젝트는 git remote로 정해지는 저장소 단위 자리다. 상단 전환으로 한 번에
// 한쪽만 보여준다.
//
// 목록은 core의 memory.list로 받고 memory.changed 이벤트가 오면 다시 받는다(파일 감시는 core가 한다).
// 편집기로 여는 것만 화면이 직접 한다(core가 준 경로, spec/03 13.1절).
const EMPTY_SIDE = { docs: [], profileDir: '', profileName: '' };

export class ProfileSection {
  private view: vscode.WebviewView | undefined;
  /** 마지막으로 받은 목록. 웹뷰가 경로로 가리키는 기억을 이름·자리로 바꾸는 근거다. */
  private entries: Record<MemoryScope, MemoryEntry[]> = { global: [], project: [] };
  /** 기억 폴더(docs/). 열기 허용 판정의 기준이다. */
  private docsDirs: Record<MemoryScope, string> = { global: '', project: '' };

  constructor(private readonly api: CoreApi) {}

  // Context 뷰가 이 섹션을 품는다 — 웹뷰는 그쪽이 만들고 여기는 손잡이만 받는다.
  attach(view: vscode.WebviewView): void {
    this.view = view;
  }

  // 웹뷰가 폐기되면 핸들을 비운다(그 사이 새 웹뷰가 붙었으면 그대로 둔다).
  detach(view: vscode.WebviewView): void {
    if (this.view === view) this.view = undefined;
  }

  // 호스트가 못 알아본 메시지를 넘겨받는다. 처리했으면 true.
  async handleMessage(msg: { type?: string; scope?: MemoryScope; path?: string; pinned?: boolean }): Promise<boolean> {
    switch (msg.type) {
      case 'ltm:list':
        await this.sendData();
        return true;
      case 'ltm:openFolder':
        await this.handleOpenFolder(msg.scope as MemoryScope);
        return true;
      case 'doc:pin':
        await this.handlePinDoc(msg.path as string, Boolean(msg.pinned), msg.scope as MemoryScope);
        return true;
      case 'doc:open':
        await this.handleOpenDoc(msg.path as string, msg.scope as MemoryScope);
        return true;
      default:
        return false;
    }
  }

  // 기억이 바뀌었을 때(memory.changed, 붙을 때) 목록을 다시 보낸다.
  refresh(): void {
    void this.sendData();
  }

  private async sendData(): Promise<void> {
    const workspaceId = this.api.workspace()?.workspaceId;
    if (!workspaceId) {
      this.postMessage({ type: 'ltm:data', global: EMPTY_SIDE, project: null });
      return;
    }
    try {
      const [list, paths] = await Promise.all([
        this.api.memory.list({ workspaceId }),
        this.api.memory.paths({ workspaceId }),
      ]);
      this.entries = { global: list.global, project: list.project };
      this.docsDirs = { global: paths.global, project: paths.project };
      const side = (scope: MemoryScope) => ({
        docs: orderMemoryRows(this.entries[scope].map(toMemoryRow)),
        // 웹뷰는 이 경로의 마지막 마디(프로필 이름)만 보인다. 기억 폴더(docs/)의 위 폴더다.
        profileDir: this.docsDirs[scope] ? dirname(this.docsDirs[scope]) : '',
        profileName: this.docsDirs[scope] ? path.name(path.read(dirname(this.docsDirs[scope]))) : '',
      });
      this.postMessage({ type: 'ltm:data', global: side('global'), project: side('project') });
    } catch (err) {
      output.warn(`profilePanel: memory.list failed — ${err instanceof Error ? err.message : String(err)}`);
    }
  }

  private async handleOpenFolder(scope: MemoryScope): Promise<void> {
    const dir = scope === 'project' || scope === 'global' ? this.docsDirs[scope] : '';
    if (!dir) return;
    await vscode.commands.executeCommand('revealFileInOS', vscode.Uri.file(dir));
  }

  private async handlePinDoc(docPath: string, pinned: boolean, scope: MemoryScope): Promise<void> {
    const entry = this.find(scope, docPath);
    const workspaceId = this.api.workspace()?.workspaceId ?? undefined;
    if (entry) {
      try {
        await this.api.memory.setPinned({ scope, name: entry.name, pinned, workspaceId });
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        output.warn(`profilePanel: pin failed — ${msg}`);
        void vscode.window.showWarningMessage(vscode.l10n.t('Ergane: Couldn’t change the pin: {0}', msg));
      }
    }
    await this.sendData();
  }

  private async handleOpenDoc(docPath: string, scope: MemoryScope): Promise<void> {
    if (!this.find(scope, docPath) || !isProfileDocPath(this.docsDirs[scope], docPath)) {
      output.warn(`profilePanel: rejected doc:open outside profile docs — ${docPath}`);
      return;
    }
    try {
      await vscode.window.showTextDocument(vscode.Uri.file(docPath), { preview: false });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      output.warn(`profilePanel: open doc failed — ${msg}`);
      void vscode.window.showWarningMessage(vscode.l10n.t('Ergane: Couldn’t open the document: {0}', msg));
    }
  }

  private find(scope: MemoryScope, docPath: string): MemoryEntry | undefined {
    if (scope !== 'global' && scope !== 'project') return undefined;
    return typeof docPath === 'string' ? this.entries[scope].find((e) => e.path === docPath) : undefined;
  }

  private postMessage(msg: unknown): void {
    this.view?.webview.postMessage(msg);
  }

  // 라벨은 IDE 언어를 따른다(l10n). 데스크탑 ProfilePanel.tsx와 달리 기존엔 한국어 고정이었음.
  private labels() {
    return {
      scopeGlobal: vscode.l10n.t('Global'),
      scopeProject: vscode.l10n.t('Project'),
      openFolder: vscode.l10n.t('Open folder'),
      openFolderTitle: vscode.l10n.t('Open memory folder'),
      profileDocs: vscode.l10n.t('Saved memories'),
      noDocs: vscode.l10n.t('Memories saved by agents appear here.'),
      pinnedGroup: vscode.l10n.t('Pinned'),
      types: {
        user: vscode.l10n.t('User'),
        feedback: vscode.l10n.t('Feedback'),
        project: vscode.l10n.t('Project'),
        reference: vscode.l10n.t('Reference'),
      },
      pinDoc: vscode.l10n.t('Pin to session start'),
      unpinDoc: vscode.l10n.t('Unpin'),
      openDocTitle: vscode.l10n.t('Double-click to edit'),
    };
  }

  // 아래 셋은 Context 웹뷰 문서에 끼워 넣는 조각이다. 선택자는 모두 #ltmBody 아래로
  // 묶어 같은 문서에 사는 Context 쪽 규칙(.empty 등)과 안 부딪히게 한다.
  css(): string {
    return /*css*/ `
    #ltmBody { padding: var(--pad); }
    #ltmBody .profile-loc {
      display: flex;
      align-items: center;
      gap: 6px;
      padding: 4px 0 10px;
      margin-bottom: 8px;
      border-bottom: 2px solid var(--vscode-widget-border, #444);
    }
    #ltmBody .profile-loc-name {
      flex: 1;
      font-size: 12px;
      font-weight: 600;
      color: var(--vscode-foreground);
    }
    #ltmBody .open-folder {
      display: inline-flex;
      align-items: center;
      gap: 4px;
      background: transparent;
      border: 1px solid var(--vscode-button-border, var(--vscode-widget-border, #444));
      color: var(--vscode-foreground);
      cursor: pointer;
      font-size: 11px;
      padding: 3px 8px;
      border-radius: 4px;
    }
    #ltmBody .open-folder:hover {
      background: var(--vscode-toolbar-hoverBackground, rgba(255,255,255,0.1));
    }
    #ltmBody .open-folder:disabled { opacity: 0.4; cursor: default; }
    #ltmBody .open-folder svg { width: 14px; height: 14px; fill: currentColor; }
    #ltmBody .segmented {
      display: flex;
      gap: 2px;
      padding: 2px;
      border-radius: 5px;
      background: var(--vscode-button-secondaryBackground, rgba(255,255,255,0.06));
      margin-bottom: 10px;
    }
    #ltmBody .segmented button {
      flex: 1;
      cursor: pointer;
      font: inherit;
      font-size: 11.5px;
      padding: 4px 0;
      border: none;
      border-radius: 4px;
      background: transparent;
      color: var(--vscode-descriptionForeground);
      display: inline-flex;
      align-items: center;
      justify-content: center;
      gap: 5px;
    }
    #ltmBody .segmented button[aria-pressed="true"] {
      background: var(--vscode-editor-background, rgba(0,0,0,0.35));
      color: var(--vscode-foreground);
    }
    #ltmBody .sechead {
      display: flex;
      align-items: center;
      gap: 6px;
      margin: 14px 0 6px;
      font-size: 11px;
      font-weight: 600;
      text-transform: uppercase;
      letter-spacing: 0.5px;
      color: #7DA1C7;
    }
    #ltmBody .sechead-count {
      font-size: 10px;
      font-weight: normal;
      padding: 0 5px;
      border-radius: 8px;
      background: var(--vscode-badge-background);
      color: var(--vscode-badge-foreground);
    }
    #ltmBody .empty {
      color: var(--vscode-descriptionForeground);
      font-style: italic;
      font-size: 12px;
      text-align: center;
      padding: 16px 0;
    }
    #ltmBody .doc-group { margin-bottom: 8px; }
    #ltmBody .doc-cat {
      font-size: 10px;
      font-weight: 600;
      text-transform: uppercase;
      letter-spacing: 0.5px;
      color: var(--vscode-descriptionForeground);
      margin-bottom: 3px;
    }
    #ltmBody .doc {
      display: flex;
      align-items: flex-start;
      gap: 6px;
      padding: 4px 8px;
      border-radius: 4px;
      cursor: pointer;
    }
    #ltmBody .doc:hover { background: var(--vscode-list-hoverBackground, rgba(255,255,255,0.04)); }
    #ltmBody .doc-main { flex: 1; min-width: 0; }
    #ltmBody .doc-title { font-size: 12px; line-height: 1.4; word-break: break-word; }
    #ltmBody .doc-summary {
      font-size: 11px;
      color: var(--vscode-descriptionForeground);
      line-height: 1.3;
      word-break: break-word;
    }
    #ltmBody .doc-pin {
      flex: 0 0 auto;
      width: 22px;
      height: 22px;
      margin-top: -1px;
      padding: 0;
      border: none;
      border-radius: 4px;
      background: transparent;
      color: var(--vscode-descriptionForeground);
      opacity: 0.55;
      cursor: pointer;
      display: inline-flex;
      align-items: center;
      justify-content: center;
    }
    #ltmBody .doc:hover .doc-pin { opacity: 0.85; }
    #ltmBody .doc-pin:hover:not(:disabled) {
      opacity: 1;
      color: var(--vscode-foreground);
      background: var(--vscode-toolbar-hoverBackground, rgba(255,255,255,0.1));
    }
    #ltmBody .doc-pin[aria-pressed="true"] {
      opacity: 1;
      color: var(--vscode-foreground);
    }
    #ltmBody .doc-pin:disabled { opacity: 0.35; cursor: default; }
    #ltmBody .doc-pin svg { width: 14px; height: 14px; display: block; }
`;
  }

  bodyHtml(): string {
    const L = this.labels();
    return /*html*/ `
  <div class="segmented" id="scopeSwitch">
    <button type="button" data-scope="global" aria-pressed="true">${L.scopeGlobal}</button>
    <button type="button" data-scope="project" aria-pressed="false">${L.scopeProject}</button>
  </div>
  <div class="profile-loc">
    <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor"><path d="M14.5 3H7.71l-.85-.85L6.51 2h-5l-.5.5v11l.5.5h13l.5-.5v-10L14.5 3zm-.51 8.49V13h-12V7h4.49l.35-.15.86-.86H14v1.5l-.01 4z"/></svg>
    <span class="profile-loc-name">default</span>
    <button id="openFolderBtn" class="open-folder" disabled title="${L.openFolderTitle}">
      <svg viewBox="0 0 16 16" fill="currentColor"><path d="M14.5 3H7.71l-.85-.85L6.51 2h-5l-.5.5v11l.5.5h13l.5-.5v-10L14.5 3zm-.51 8.49V13h-12V7h4.49l.35-.15.86-.86H14v1.5l-.01 4z"/></svg>
      ${L.openFolder}
    </button>
  </div>

  <div id="ltmContent"></div>
`;
  }

  // 같은 문서를 Context 쪽 스크립트와 나눠 쓴다 — 이름을 밖으로 흘리지 않게 감싼다.
  script(): string {
    const L = this.labels();
    return /*js*/ `
  (function () {
    const vscode = window.__abApi;
    const L = ${JSON.stringify(L)};
    const contentEl = document.getElementById('ltmContent');
    const openFolderBtn = document.getElementById('openFolderBtn');

    let busy = false;
    let scope = 'global';
    // 양쪽 데이터를 함께 받아두고 전환은 다시 그리기만 한다 — 누를 때마다 왕복하지 않는다.
    let sides = { global: { docs: [], profileDir: '' }, project: null };

    const switchEl = document.getElementById('scopeSwitch');
    const locNameEl = document.querySelector('.profile-loc-name');

    switchEl.addEventListener('click', (e) => {
      const btn = e.target.closest('button[data-scope]');
      if (!btn || btn.getAttribute('data-scope') === scope) return;
      scope = btn.getAttribute('data-scope');
      paint();
    });

    openFolderBtn.addEventListener('click', () => {
      const side = sides[scope];
      if (!side || !side.profileDir) return;
      vscode.postMessage({ type: 'ltm:openFolder', scope: scope });
    });

    const PIN_SVG_OUTLINE = '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" stroke-linecap="round"><path d="M5 2.5h6v1.5L9.5 5.5v3l2 1.8V11H4.5v-.7l2-1.8v-3L5 4V2.5z"/><path d="M8 11v3.5"/></svg>';
    const PIN_SVG_FILLED = '<svg viewBox="0 0 16 16" fill="currentColor"><path d="M5 2h6a.5.5 0 0 1 .5.5V4a.5.5 0 0 1-.15.35L9.8 5.9v2.4l1.95 1.75a.5.5 0 0 1 .17.37V11a.5.5 0 0 1-.5.5H8.6v3a.6.6 0 0 1-1.2 0v-3H4.6a.5.5 0 0 1-.5-.5v-.58a.5.5 0 0 1 .17-.37L6.2 8.3V5.9L4.65 4.35A.5.5 0 0 1 4.5 4V2.5A.5.5 0 0 1 5 2z"/></svg>';

    function esc(s) {
      const d = document.createElement('div');
      d.textContent = s == null ? '' : String(s);
      return d.innerHTML.replace(/"/g, '&quot;').replace(/'/g, '&#39;');
    }

    window.addEventListener('message', (e) => {
      const msg = e.data;
      if (msg.type === 'ltm:data') {
        busy = false;
        sides = { global: msg.global || { docs: [], profileDir: '' }, project: msg.project || null };
        // 프로젝트 기억이 없는 저장소면 그쪽으로 못 넘어간다.
        if (!sides.project && scope === 'project') scope = 'global';
        paint();
      }
    });

    // 전환 상태와 목록을 한 번에 맞춘다.
    function paint() {
      switchEl.querySelectorAll('button[data-scope]').forEach((b) => {
        const s = b.getAttribute('data-scope');
        b.setAttribute('aria-pressed', String(s === scope));
      });
      const side = sides[scope] || { docs: [], profileDir: '' };
      const dirName = side.profileName || '';
      locNameEl.textContent = dirName || '—';
      openFolderBtn.disabled = !side.profileDir;
      render(side.docs);
    }

    function render(docs) {
      let html = '';

      // 기억 목록 (고정 묶음, 그다음 유형별 묶음)
      html += '<div class="sechead"><span>' + L.profileDocs + '</span>' +
        (docs.length > 0 ? '<span class="sechead-count">' + docs.length + '</span>' : '') + '</div>';
      if (docs.length === 0) {
        html += '<div class="empty">' + L.noDocs + '</div>';
      } else {
        const groups = [];
        const byCat = {};
        // 호스트가 고정 → 유형 순으로 정렬해 보낸다. 고정된 기억은 유형 대신 '고정' 묶음 하나로 묶는다.
        docs.forEach((d) => {
          const key = d.pinned === true ? 'pinned:' : 'type:' + d.type;
          if (!byCat[key]) { byCat[key] = []; groups.push({ label: d.pinned === true ? L.pinnedGroup : (Object.prototype.hasOwnProperty.call(L.types, d.type) ? L.types[d.type] : d.type), docs: byCat[key] }); }
          byCat[key].push(d);
        });
        groups.forEach((g) => {
          html += '<div class="doc-group"><div class="doc-cat">' + esc(g.label) + '</div>';
          g.docs.forEach((d) => {
            const pinned = d.pinned === true;
            const pinLabel = pinned ? L.unpinDoc : L.pinDoc;
            html += '<div class="doc" data-path="' + esc(d.path) + '">';
            html += '<div class="doc-main" title="' + esc(L.openDocTitle) + '">';
            html += '<div class="doc-title">' + esc(d.name) + '</div>';
            if (d.description) html += '<div class="doc-summary">' + esc(d.description) + '</div>';
            html += '</div>';
            html += '<button type="button" class="doc-pin" data-pin="' + esc(d.path) + '" data-pinned="' + String(pinned) + '" aria-pressed="' + String(pinned) + '" title="' + esc(pinLabel) + '" aria-label="' + esc(pinLabel) + '"' + (busy ? ' disabled' : '') + '>';
            html += pinned ? PIN_SVG_FILLED : PIN_SVG_OUTLINE;
            html += '</button>';
            html += '</div>';
          });
          html += '</div>';
        });
      }

      contentEl.innerHTML = html;
      bindActions();
    }

    function bindActions() {
      contentEl.querySelectorAll('button[data-pin]').forEach((btn) => {
        btn.addEventListener('click', (e) => {
          e.stopPropagation();
          if (busy) return;
          const docPath = btn.getAttribute('data-pin');
          const wasPinned = btn.getAttribute('data-pinned') === 'true';
          if (!docPath) return;
          busy = true;
          contentEl.querySelectorAll('button[data-pin]').forEach((b) => { b.disabled = true; });
          vscode.postMessage({ type: 'doc:pin', path: docPath, pinned: !wasPinned, scope: scope });
        });
      });
      contentEl.querySelectorAll('.doc[data-path]').forEach((row) => {
        row.addEventListener('dblclick', (e) => {
          if (e.target.closest('.doc-pin')) return;
          const docPath = row.getAttribute('data-path');
          if (!docPath) return;
          vscode.postMessage({ type: 'doc:open', path: docPath, scope: scope });
        });
      });
    }

    // 섹션을 펼칠 때 호스트 쪽 스크립트가 부른다 — 접혀 있는 동안의 변화를 따라잡는다.
    window.__abLtmRefresh = function () { vscode.postMessage({ type: 'ltm:list' }); };

    vscode.postMessage({ type: 'ltm:list' });
  })();
`;
  }
}
