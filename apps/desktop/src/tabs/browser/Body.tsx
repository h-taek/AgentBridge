// 브라우저 탭 몸체. 파일에서 외부로 이동한 탭은 뷰어와 웹뷰를 유지해 뒤로 이동할 수 있다.
import { createMemo, createSignal, Match, Switch } from 'solid-js';
import { homeDir } from '@tauri-apps/api/path';
import { t } from '../../i18n';
import { rootsOf } from '../../panels/files/roots';
import { findTab } from '../../state/actions';
import type { Tab } from '../../state/model';
import { closeTab, focusTab, openFileTab, setTabData, state } from '../../state/store';
import { AddressBar } from './AddressBar';
import { classifyAddress, type Target } from './address';
import { FileViewer } from './FileViewer';
import { WebPage } from './WebPage';
import { navigate } from './api';
import './browser.css';
import { ApprovalBox } from './agent/ApprovalBox';
import { DialogBox } from './agent/DialogBox';
import { Summary } from './agent/SummaryLine';
import { noteNavigation } from './agent/approval';
import { createEffect } from 'solid-js';

export interface BrowserTabData {
  /** 주소: 워크스페이스 HTML이면 절대 경로, 웹 페이지면 `http(s)://` 주소. 빈 글이면 새 탭이다. */
  address: string;
  /** 웹 페이지의 제목(탭 제목). 워크스페이스 HTML은 파일 이름이다. */
  title?: string;
}

const [home, setHome] = createSignal<string | null>(null);
let homeAsked = false;

export function BrowserBody(props: { tab: Tab & { data: BrowserTabData }; visible: boolean; focused: boolean }) {
  if (!homeAsked) {
    homeAsked = true;
    homeDir().then(setHome, () => undefined);
  }
  createEffect(() => noteNavigation(props.tab.id, props.tab.data.address));
  const workspacePath = () => findTab(state, props.tab.id)?.path ?? '';
  const roots = () => (workspacePath() ? rootsOf(workspacePath()) : []);
  const target = createMemo(() => classifyAddress(props.tab.data.address, roots(), home()));
  const [error, setError] = createSignal('');
  const [retainViewer, setRetainViewer] = createSignal(false);
  const [lastFile, setLastFile] = createSignal<{ path: string; root: string } | null>(null);

  const submit = (text: string) => {
    const r = classifyAddress(text, roots(), home());
    if (r.kind === 'error') {
      setError(t(`browser.err.${r.reason}`));
      return;
    }
    setError('');
    if (retainViewer() && r.kind === 'web') {
      void navigate(props.tab.id, r.url).catch(() => undefined);
      return;
    }
    const address = r.kind === 'file' ? r.path : r.url;
    if (address !== props.tab.data.address) setTabData(props.tab.id, { address });
  };

  const fileTarget = () => {
    const current = target();
    if (current.kind === 'file') { setLastFile({ path: current.path, root: current.root }); return current; }
    return lastFile()!;
  };
  const webTarget = () => target() as Extract<Target, { kind: 'web' }>;

  return (
    <div class="br-v" data-visible={props.visible} data-probe="browser.root">
      <Switch>
        <Match when={target().kind === 'file' || retainViewer()}>
          <FileViewer
            tabId={props.tab.id}
            workspacePath={workspacePath()}
            file={fileTarget().path}
            root={fileTarget().root}
            visible={props.visible}
            focused={props.focused}
            onFocus={() => focusTab(props.tab.id)}
            onSubmit={submit}
            addressError={error()}
            onPage={(file) => {
              setError('');
              setTabData(props.tab.id, { address: file });
            }}
            onLeave={(url) => {
              setRetainViewer(true);
              setError('');
              setTabData(props.tab.id, { address: url });
            }}
            onWebReport={(url, title) => { setError(''); setTabData(props.tab.id, { address: url, title }); }}
            onSource={(page) => {
              openFileTab(page);
              closeTab(props.tab.id);
            }}
          />
        </Match>
        <Match when={target().kind === 'web'}>
          <WebPage
            tabId={props.tab.id}
            workspacePath={workspacePath()}
            url={webTarget().url}
            visible={props.visible}
            focused={props.focused}
            onSubmit={submit}
            addressError={error()}
            onFocus={() => focusTab(props.tab.id)}
            onReport={(url, title) => {
              setError('');
              setTabData(props.tab.id, { address: url, title });
            }}
          />
        </Match>
        <Match when={true}>
          <AddressBar value="" onSubmit={submit} error={error() || (props.tab.data.address ? t(`browser.err.${(target() as { reason: string }).reason}`) : '')} autofocus />
          <div class="br-stage" data-probe="browser.stage">
            <div class="br-state" data-probe="browser.state" data-state="empty">
              <div class="br-msg">{t('browser.empty')}</div>
            </div>
          </div>
        </Match>
      </Switch>
      <ApprovalBox tabId={props.tab.id} />
      <DialogBox tabId={props.tab.id} visible={props.visible} />
      <Summary tabId={props.tab.id} />
    </div>
  );
}
