// 브라우저 탭 몸체. 파일에서 외부로 이동한 탭은 뷰어와 웹뷰를 유지해 뒤로 이동할 수 있다.
import { createMemo, createSignal, Match, onCleanup, Switch, untrack } from 'solid-js';
import { online } from '../../core/devices';
import { homeOf } from '../../core/home';
import { holdPorts, isLoopback, missingPort, openPort, reach, refreshPorts, toLocal, toRemote } from '../../core/ports';
import { deviceOf, LOCAL, pathOf, refOf } from '../../core/ref';
import { t } from '../../i18n';
import { rootsOf } from '../../panels/files/roots';
import { findTab } from '../../state/actions';
import type { Tab } from '../../state/model';
import { closeTab, focusTab, openFileTab, setTabData, errorText, state } from '../../state/store';
import { AddressBar } from './AddressBar';
import { classifyAddress } from './address';
import { FileViewer } from './FileViewer';
import { linkedFile } from './popups';
import { WebPage } from './WebPage';
import { isBorn, navigate } from './api';
import './browser.css';
import { DialogBox } from './agent/DialogBox';
import { createEffect } from 'solid-js';

export interface BrowserTabData {
  /** 주소: 워크스페이스 HTML이면 절대 경로, 웹 페이지면 `http(s)://` 주소. 빈 글이면 새 탭이다. */
  address: string;
  /** 웹 페이지의 제목(탭 제목). 워크스페이스 HTML은 파일 이름이다. */
  title?: string;
}

export function BrowserBody(props: { tab: Tab & { data: BrowserTabData }; visible: boolean; focused: boolean }) {
  const workspacePath = () => findTab(state, props.tab.id)?.path ?? '';
  // 주소는 그 워크스페이스의 기기 안에서 읽는다(파일은 그 기기의 경로).
  const device = () => deviceOf(workspacePath());
  const roots = () => (workspacePath() ? rootsOf(workspacePath()).map(pathOf) : []);
  const home = () => homeOf(device());
  const target = createMemo(() => classifyAddress(props.tab.data.address, roots(), home()));
  // 원격의 localhost는 먼저 이어야 한다. 이을 때까지 페이지를 열지 않는다(이 기기의 같은 포트를 열지 않게).
  const pageUrl = () => {
    const c = target();
    return c.kind === 'web' && missingPort(device(), c.url) === null ? toLocal(device(), c.url) : null;
  };
  /** 페이지가 새 창으로 연 탭은 주소가 정해지기 전에도 웹뷰가 있다. 주소는 페이지가 알려 온다. */
  const popup = untrack(() => isBorn(props.tab.id));
  const webUrl = createMemo<string>((prev) => pageUrl() ?? prev, 'about:blank');
  createEffect(() => {
    const c = target();
    const port = c.kind === 'web' ? missingPort(device(), c.url) : null;
    if (port === null || !online(device())) return;
    openPort(device(), port).catch((e: unknown) => setError(errorText(e)));
  });
  // 한 번 쓴 탭은 닫힐 때까지 포트를 쥔다(다른 사이트에 갔다가 뒤로 올 수 있다). 워크스페이스 HTML의 뷰어도 원격의 localhost다.
  const usesPorts = createMemo<boolean>((was) => {
    const c = target();
    return was || (device() !== LOCAL && (c.kind === 'file' || (c.kind === 'web' && isLoopback(c.url))));
  }, false);
  createEffect(() => {
    if (usesPorts()) onCleanup(holdPorts(untrack(device)));
  });
  /** 원격 페이지가 아직 잇지 않은 원격 포트로 가려다 실패했다: 잇고 다시 연다. */
  const rescue = (url: string) => {
    // 이미 이은 포트에서 실패했으면 원격 서버가 꺼진 것이다. 다시 잇지 않는다.
    const there = toRemote(device(), url);
    return missingPort(device(), there) === null ? null : reach(device(), there);
  };
  const report = (url: string, title: string) => {
    setError('');
    setTabData(props.tab.id, { address: toRemote(device(), url), title });
  };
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
      void reach(device(), toRemote(device(), r.url)).then((url) => navigate(props.tab.id, url)).catch(() => undefined);
      return;
    }
    // 주소 칸에는 이은 포트가 보인다. 적어 두는 주소는 원격의 포트다.
    const address = r.kind === 'file' ? r.path : toRemote(device(), r.url);
    if (address !== props.tab.data.address) setTabData(props.tab.id, { address });
  };

  const fileTarget = () => {
    const current = target();
    if (current.kind === 'file') { setLastFile({ path: current.path, root: current.root }); return current; }
    return lastFile()!;
  };

  return (
    <div class="br-v" data-visible={props.visible} data-probe="browser.root">
      <Switch>
        <Match when={target().kind === 'file' || retainViewer()}>
          <FileViewer
            tabId={props.tab.id}
            workspacePath={workspacePath()}
            file={refOf(device(), fileTarget().path)}
            root={refOf(device(), fileTarget().root)}
            visible={props.visible}
            focused={props.focused}
            onFocus={() => focusTab(props.tab.id)}
            onSubmit={submit}
            addressError={error()}
            onPage={(file) => {
              setError('');
              setTabData(props.tab.id, { address: pathOf(file) });
            }}
            onLeave={(url) => {
              setRetainViewer(true);
              setError('');
              setTabData(props.tab.id, { address: toRemote(device(), url) });
            }}
            onWebReport={report}
            onSource={(page) => {
              // 이 탭이 있는 칸에서 편집기 탭으로 바꾼다(칸이 잠겨 있어도).
              openFileTab(page, { groupId: findTab(state, props.tab.id)?.groupId });
              closeTab(props.tab.id);
            }}
          />
        </Match>
        <Match when={pageUrl() ?? popup}>
          <WebPage
            tabId={props.tab.id}
            workspacePath={workspacePath()}
            url={webUrl()}
            rescue={rescue}
            onNavigationStart={(url) => refreshPorts(device(), url)}
            onNavigationFinished={(url) => {
              void linkedFile(props.tab.id, url).then((file) => file !== null && setTabData(props.tab.id, { address: pathOf(file) }));
            }}
            visible={props.visible}
            focused={props.focused}
            onSubmit={submit}
            addressError={error()}
            onFocus={() => focusTab(props.tab.id)}
            onReport={report}
          />
        </Match>
        <Match when={true}>
          <AddressBar value={target().kind === 'web' ? props.tab.data.address : ''} onSubmit={submit} error={error() || (target().kind === 'error' && props.tab.data.address ? t(`browser.err.${(target() as { reason: string }).reason}`) : '')} autofocus={props.focused} />
          <div class="br-stage" data-probe="browser.stage">
            <div class="br-state" data-probe="browser.state" data-state="empty">
              <div class="br-msg">{t(target().kind === 'web' ? 'browser.loading' : 'browser.empty')}</div>
            </div>
          </div>
        </Match>
      </Switch>
      <DialogBox tabId={props.tab.id} visible={props.visible} focused={props.focused} />
    </div>
  );
}
