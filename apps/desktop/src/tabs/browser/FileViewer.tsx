// 워크스페이스 HTML을 core 뷰어 서버와 공통 자식 웹뷰로 연다.
import { createEffect, createSignal, on, onCleanup, onMount, Show, untrack } from 'solid-js';
import { buildPagePrompt, buildViewerPrompt } from '@ergane/ui/payload';
import { on as onCore, onReady, request } from '../../core/client';
import { reach } from '../../core/ports';
import { displayPath, parentRef, samePath, deviceOf, LOCAL, pathOf } from '../../core/ref';
import { t } from '../../i18n';
import { fsList, fsRealPath } from '../../panels/files/api';
import { state } from '../../state/store';
import { Icon } from '../../ui/icons';
import { AddressBar } from './AddressBar';
import { reload } from './api';
import { docRelativePath, fileCandidates, fileTitle, registeredPath, webCandidates, type PageState } from './viewerModel';
import { WebPage } from './WebPage';
import { agentTabId } from './agent/owners';
import { VIEWER_SITE } from './siteZoom';
import { markGone } from './live';

/** 뷰어를 연 탭마다, 그 뷰어 서버의 주소가 가리키는 워크스페이스 파일을 찾는 함수. */
const viewers = new Map<string, (url: string) => Promise<string | null>>();
/** `tabId` 탭의 뷰어 서버가 내보낸 페이지의 파일. 아니면 null. */
export const viewerFile = (tabId: string, url: string): Promise<string | null> => viewers.get(tabId)?.(url) ?? Promise.resolve(null);

async function fileExists(path: string): Promise<boolean> {
  const parent = parentRef(path);
  try { return parent !== null && (await fsList(parent)).some((e) => samePath(e.path, path)); }
  catch { return false; }
}

export function FileViewer(props: {
  tabId: string;
  workspacePath: string;
  file: string;
  root: string;
  visible: boolean;
  focused: boolean;
  onSubmit: (text: string) => void;
  addressError?: string;
  onPage: (file: string) => void;
  onSource: (page: string) => void;
  onLeave: (url: string) => void;
  onWebReport?: (url: string, title: string) => void;
  onFocus?: () => void;
}) {
  const [page, setPage] = createSignal(untrack(() => props.file));
  const [src, setSrc] = createSignal<string | null>(null);
  const [pageState, setPageState] = createSignal<PageState>('loading');
  const [detail, setDetail] = createSignal('');
  const [fresh, setFresh] = createSignal(false);
  const [viewingFile, setViewingFile] = createSignal(true);
  const device = untrack(() => deviceOf(props.workspacePath));
  let agent = false;
  let pickedUrl = '';
  let viewerId: string | null = null;
  let rootNow = untrack(() => props.root);
  let realRoot: Promise<string | null> = Promise.resolve(null);
  let reported = untrack(() => props.file);
  let generation = 0;
  let navigation = 0;
  let confirmed = -1;
  let disposed = false;

  function closeViewer() {
    const id = viewerId;
    viewerId = null;
    if (id) void request('viewer.close', { viewerId: id }, device).catch(() => undefined);
  }
  async function start(file: string, root: string) {
    const gen = ++generation;
    ++navigation;
    confirmed = -1;
    agent = false;
    setViewingFile(true);
    setFresh(false);
    setSrc(null);
    closeViewer();
    setPage(file);
    setPageState('loading');
    setDetail('');
    rootNow = root;
    realRoot = fsRealPath(root).catch(() => null);
    try {
      const opened = await request('viewer.open', { root, file });
      if (disposed || gen !== generation) {
        void request('viewer.close', { viewerId: opened.viewerId }, device).catch(() => undefined);
        return;
      }
      viewerId = opened.viewerId;
      const url = await reach(device, opened.url);
      if (disposed || gen !== generation) return;
      setSrc(url);
      setPageState('');
    } catch {
      if (disposed || gen !== generation) return;
      markGone(props.tabId);
      setPageState('serverError');
      setDetail(t('browser.serverFailed'));
    }
  }
  /** 이 뷰어 서버가 내보낸 페이지의 파일. 아니면 null. */
  async function fileOf(url: string): Promise<string | null> {
    if (!viewerId || !src()) return null;
    try {
      const parsed = new URL(url);
      if (parsed.origin !== new URL(src()!).origin) return null;
      const result = await request('viewer.resolve', { viewerId, url: parsed.pathname }, device);
      return registeredPath(result.file, await realRoot, rootNow);
    } catch { return null; }
  }
  async function confirmPage(url: string) {
    const id = viewerId;
    const nav = ++navigation;
    confirmed = -1;
    const mapped = await fileOf(url);
    if (mapped === null || disposed || viewerId !== id || navigation !== nav) return;
    confirmed = nav;
    setViewingFile(true);
    setPage(mapped);
    reported = mapped;
    props.onPage(mapped);
  }
  function pageChanged(url: string) {
    if (!src() || disposed) return;
    pickedUrl = url;
    try {
      const parsed = new URL(url);
      if ((parsed.protocol === 'http:' || parsed.protocol === 'https:') && parsed.origin !== new URL(src()!).origin) {
        if (viewingFile()) {
          ++navigation;
          confirmed = -1;
          setViewingFile(false);
          props.onLeave(parsed.href);
        }
      }
    } catch { /* 주소가 완성되기 전이다. */ }
  }
  async function fileChanged() {
    const current = page();
    const exists = await fileExists(current);
    if (disposed || current !== page()) return;
    if (!viewingFile()) return;
    if (agent) { setFresh(true); return; }
    if (!exists) {
      confirmed = -1;
      setFresh(false);
      setPageState('missing');
      setDetail(t('browser.fileMissing', [fileTitle(current)]));
      return;
    }
    setPageState('');
    void reload(props.tabId).catch(() => undefined);
  }
  onMount(() => {
    const offChanged = onCore('viewer.fileChanged', (p, _epoch, from = LOCAL) => { if (from === device && p.viewerId === viewerId) void fileChanged(); });
    const offReady = onReady((r) => { if (r.reconnected && (r.device ?? LOCAL) === device) void start(page(), props.root); });
    onCleanup(() => { offChanged(); offReady(); });
    void start(props.file, props.root);
  });
  viewers.set(untrack(() => props.tabId), fileOf);
  onCleanup(() => { viewers.delete(props.tabId); disposed = true; ++generation; ++navigation; closeViewer(); });
  createEffect(on(() => props.file, (file) => {
    if (file === reported) return;
    reported = file;
    void start(file, props.root);
  }, { defer: true }));

  const source = () => <><Show when={fresh()}><span class="bfresh" title={t('browser.freshHint')} data-probe="browser.top.fresh"><Icon name="check" size={12} />{t('browser.fresh')}</span></Show><span class="ib" role="button" title={t('browser.source')} data-probe="browser.top.source" onClick={() => props.onSource(page())}><Icon name="file" size={15} /></span></>;
  return <>
    <Show when={src()} fallback={<AddressBar value={displayPath(page())} icon="file" onSubmit={props.onSubmit} error={props.addressError} right={source()} />}>
      {(url) => <WebPage
        tabId={props.tabId} workspacePath={props.workspacePath} url={url()} loadUrl={url()}
        display={viewingFile() ? { value: displayPath(page()), icon: 'file' } : undefined} extraRight={viewingFile() ? source() : undefined}
        visible={props.visible && pageState() !== 'missing'} hideStage={pageState() === 'missing'} focused={props.focused}
        onSubmit={props.onSubmit} addressError={props.addressError} onReport={(address, title) => { if (!viewingFile() && new URL(address).origin !== new URL(url()).origin) props.onWebReport?.(address, title); }} onFocus={props.onFocus}
        candidates={() => viewingFile() ? fileCandidates(state.sessions[props.workspacePath] ?? [], page()) : webCandidates(state.sessions[props.workspacePath] ?? [])}
        siteKey={viewingFile() ? VIEWER_SITE : undefined}
        onModeChange={(value) => { agent = value; if (!value && fresh()) { setFresh(false); void fileChanged(); } }}
        onPageChanged={pageChanged}
        onNavigationStart={() => { ++navigation; confirmed = -1; }}
        onNavigationFinished={(value) => { pageChanged(value); void confirmPage(value); }}
        pickNavigation={() => navigation}
        acceptPick={(picked) => !viewingFile() || picked.nav === confirmed ? null : t('browser.pageChecking')}
        buildPrompt={(session, el, note, picked) => {
          const ref = picked.ref ? { tab: agentTabId(props.tabId), ref: picked.ref } : undefined;
          return viewingFile() ? buildViewerPrompt(docRelativePath(pathOf(session.cwd), pathOf(page())), el, note, ref) : buildPagePrompt(pickedUrl, el, note, ref);
        }}
      />}
    </Show>
    <Show when={pageState() !== ''}>
      <div class="br-stage" data-probe="browser.stage"><div class="br-state" data-probe="browser.state" data-state={pageState()}>
        <Show when={pageState() === 'loading'}><div class="br-load">{t('browser.loading')}<i>.</i><i>.</i><i>.</i></div></Show>
        <Show when={detail()}><div class="br-msg">{detail()}</div></Show>
        <Show when={pageState() === 'serverError'}><button type="button" class="br-btn" data-probe="browser.state.retry" onClick={() => void start(page(), props.root)}>{t('browser.retry')}</button></Show>
      </div></div>
    </Show>
  </>;
}
