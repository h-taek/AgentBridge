// 공통 틀(spec/02 6.1절, 목업 01). 왼쪽 패널 · 가운데(탭바 + 탭 영역 또는 화면) · 오른쪽 패널과 오버레이를 깐다.
// 뜰 때 core 연결을 시작하고(src/core/client — 백엔드는 첫 채널 등록 때 붙기 시작한다), 창 복원, 알림, 종료 확인, 단축키를 건다.
// - 홈·탭 화면에만 탭바가 있다. 새 세션·컨텍스트·메모리·코드 그래프는 탭바 없이 가운데 전체, 설정은 창 전체를 쓴다.
import { For, Show, onCleanup, onMount } from 'solid-js';
import { hostOs } from '@ergane/ui/platform';
import { Dynamic } from 'solid-js/web';
import { readAppSettings } from '../app_store/api';
import '../commands/all';
import { listenKeybindings } from '../commands/registry';
import { startWebPageKeys } from '../commands/webPageKeys';
import { conn } from '../core/client';
import { mountRemoteDialogs } from '../overlays/remote';
import { startRemotes } from './remotes';
import { setLanguage, t } from '../i18n';
import { OverlayHost } from '../overlays/host';
import { getScreen } from '../screens/registry';
import type { Center } from '../state/model';
import { connectStore, restoreWindow, setLeft, state } from '../state/store';
import { connectRelease } from './release';
import { Icon } from '../ui/icons';
import { startConnectionScreens } from './connection';
import { listenFileDrops } from './fileDrop';
import { LeftPanel } from './LeftPanel';
import { startNotices } from './notices';
import { startWhatsNew } from '../overlays/whatsNew/WhatsNew';
import { startQuitGuard } from './quit';
import { startUpdater } from './updater';
import { RightPanel } from './RightPanel';
import { Bodies } from './Bodies';
import { startWindows } from './Detached';
import { Stage } from './Stage';
import { TabBar } from './TabBar';
import { startZoom } from './zoom';
import { loadOwners } from '../tabs/browser/agent/ownersStore';
import { startWheelDevice } from '../screens/graph/wheel';
import { startTerminalSelectAll } from '../tabs/session/selectAll';
import { startMonitorWatching } from '../tabs/monitor/watching';
import { startCoreSwitches } from '../core/switches';
import { everyWindow } from '../ui/windows';
import { WindowControls } from './WindowControls';
import './shell.css';

const SCREENS: Exclude<Center, 'tabs'>[] = ['home', 'new-session', 'context', 'memory', 'graph', 'attachments', 'settings'];

export function Shell() {
  onMount(() => {
    // core 연결은 client 모듈을 불러오는 순간 채널을 건다. 상태를 한 번 읽어 그 모듈을 확실히 띄운다.
    void conn();
    listenFileDrops();
    mountRemoteDialogs();
    const offs = [
      connectStore(),
      connectRelease(),
      startRemotes(),
      startNotices(),
      startWhatsNew(),
      startConnectionScreens(),
      startQuitGuard(),
      startUpdater(),
      listenKeybindings(),
      startWebPageKeys(),
      startTerminalSelectAll(),
      startWheelDevice(),
      startMonitorWatching(),
      startCoreSwitches(),
      startWindows(),
    ];
    if (hostOs === 'windows') offs.push(everyWindow((win) => {
      const stopDefaultMenu = (e: MouseEvent) => e.preventDefault();
      win.document.addEventListener('contextmenu', stopDefaultMenu);
      return () => win.document.removeEventListener('contextmenu', stopDefaultMenu);
    }));
    void readAppSettings()
      .then((s) => setLanguage(s.language))
      .catch(() => undefined);
    void restoreWindow();
    void loadOwners();
    void startZoom().catch(() => undefined);
    onCleanup(() => offs.forEach((off) => off()));
  });
  const full = () => state.center === 'settings';
  const showLeft = () => !full() && state.left.open;
  const showTabbar = () => state.center === 'home' || state.center === 'tabs';
  // 새 세션 화면에는 오른쪽 패널을 두지 않는다(다시 여는 단추가 있는 탭바도 없다).
  const showRight = () => !full() && state.center !== 'new-session' && state.rightPanel.open;
  const caption = () => hostOs === 'windows' && !showTabbar() && !showRight();
  return (
    <div class="shell" data-probe="shell.root" data-center={state.center}>
      <Show when={showLeft()}>
        <LeftPanel />
      </Show>
      <div class="main" classList={{ notabs: !showTabbar(), 'win-caption': caption() }}>
        <Show when={showTabbar()}>
          <TabBar />
        </Show>
        <Show when={caption()}>
          <div class="caption-row" data-tauri-drag-region><WindowControls /></div>
        </Show>
        <div class="center">
          <Show when={!showTabbar() && !full() && !state.left.open}>
            <button type="button" class="ib float-toggle" title={t('shell.left.toggle')} onClick={() => setLeft({ open: true })}>
              <Icon name="sidebar" />
            </button>
          </Show>
          <div class="layer" hidden={state.center !== 'tabs'}>
            <Stage />
          </div>
          <For each={SCREENS}>
            {(id) => (
              <Show when={state.center === id}>
                <div class="layer" data-probe={`screen.${id}`}>
                  <Show when={getScreen(id)}>{(screen) => <Dynamic component={screen().Body} />}</Show>
                </div>
              </Show>
            )}
          </For>
        </div>
      </div>
      <Show when={showRight()}>
        <RightPanel />
      </Show>
      <Bodies />
      <OverlayHost window={null} />
    </div>
  );
}
