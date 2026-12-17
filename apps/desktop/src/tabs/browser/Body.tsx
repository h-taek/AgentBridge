// 브라우저 탭 몸체(목업 10 브라우저 .br-v, spec/02 6.3절). 주소가 워크스페이스 HTML이면 core 뷰어 서버로 연 iframe(FileViewer), 웹 주소면
// 자식 웹뷰(WebPage)다. 주소 칸에서 다른 쪽 주소를 열면 몸체가 바뀐다.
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
import './browser.css';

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
  const workspacePath = () => findTab(state, props.tab.id)?.path ?? '';
  const roots = () => (workspacePath() ? rootsOf(workspacePath()) : []);
  const target = createMemo(() => classifyAddress(props.tab.data.address, roots(), home()));
  const [error, setError] = createSignal('');

  const submit = (text: string) => {
    const r = classifyAddress(text, roots(), home());
    if (r.kind === 'error') {
      setError(t(`browser.err.${r.reason}`));
      return;
    }
    setError('');
    const address = r.kind === 'file' ? r.path : r.url;
    if (address !== props.tab.data.address) setTabData(props.tab.id, { address });
  };

  const fileTarget = () => target() as Extract<Target, { kind: 'file' }>;
  const webTarget = () => target() as Extract<Target, { kind: 'web' }>;

  return (
    <div class="br-v" data-visible={props.visible} data-probe="browser.root">
      <Switch>
        <Match when={target().kind === 'file'}>
          <FileViewer
            workspacePath={workspacePath()}
            file={fileTarget().path}
            root={fileTarget().root}
            visible={props.visible}
            focused={props.focused}
            onSubmit={submit}
            addressError={error()}
            onPage={(file) => {
              setError('');
              setTabData(props.tab.id, { address: file });
            }}
            onLeave={(url) => {
              // 브라우저 탭은 브라우저다(spec/02 6.3절): 서버 밖으로 가면 그 주소를 일반 웹 페이지로 연다. 뷰어는 몸체가 바뀌며 닫힌다.
              setError('');
              setTabData(props.tab.id, { address: url });
            }}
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
    </div>
  );
}
