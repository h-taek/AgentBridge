// 일반 웹 페이지(spec/02 6.3절 브라우저): 탭 자리에 붙인 자식 웹뷰(라벨 `browser-<탭 id>`)다. 계획 4.4절.
// - 탭 자리의 DOM 사각형을 따라가며 백엔드가 웹뷰의 위치·크기를 맞춘다. 탭이 가려지면 숨긴다. 처음 보일 때 만든다.
// - 웹뷰는 앱 화면 아래에 있다. 보이는 동안 그 자리를 구멍으로 알리고(layer.ts), 위에 뜬 면은 앱 화면이 웹뷰 위에 그린다.
// - 격리 공간에서 짚은 요소와 기록 이벤트를 받는다.
// - 웹 프로세스가 죽으면 웹뷰를 숨기고 '다시 불러오기'를 안내한다.
// - 불러오는 동안 주소 칸 아래에 진행 막대를 그리고, 이동이 실패하면 웹뷰를 숨기고 '페이지를 열 수 없음'을 띄운다(spec/02 6.3절).
import { createEffect, createMemo, createSignal, on, onCleanup, onMount, Show, untrack, type JSX } from 'solid-js';
import { buildPagePrompt } from '@ergane/ui/payload';
import { t } from '../../i18n';
import { state } from '../../state/store';
import { AddressBar } from './AddressBar';
import * as api from './api';
import { BrowserIcon } from './icons';
import { Icon } from '../../ui/icons';
import { clearHole, setHole } from './layer';
import { createPicker, type PickerOptions } from './picker';
import { PickLayer } from './PickLayer';
import { worldScript, pageScript } from './pickerScript';
import { agentTabId, grant, isAwake, isLive } from './agent/owners';
import { pushRecord, resetRecords } from './agent/records';
import type { ConsoleRecord, NetworkRecord } from './page/format';
import { MoreMenu } from './MoreMenu';
import { AgentCursor } from './agent/AgentCursor';
import { Summary } from './agent/SummaryLine';
import { markOpened, markGone } from './live';
import { acceptPick, acceptRect, webCandidates } from './viewerModel';
import { onWindow, useWindow, windowIdOf, type AppWindow } from '../../ui/windows';
import { zoom as appZoom } from '../../ui/zoomLevel';
import { loadSiteZoom, siteOf, stepSiteZoom, zoomOf } from './siteZoom';

/** 웹뷰의 아래쪽 모서리를 몸체에 맞춘다: 무대의 조상 중 처음 모서리가 둥근 것. 오른쪽이 둥글면 분할 카드의 닫기 꼬리가 있는 자리다. */
function cornersOf(el: HTMLElement): { radius: number; tail: boolean } {
  for (let n: HTMLElement | null = el; n; n = n.parentElement) {
    const cs = getComputedStyle(n);
    const left = parseFloat(cs.borderBottomLeftRadius) || 0;
    const right = parseFloat(cs.borderBottomRightRadius) || 0;
    if (left > 0 || right > 0) return { radius: left, tail: right > 0 };
  }
  return { radius: 0, tail: false };
}

/** 자리를 화면 화소에 맞춘다. 어긋나면 구멍 가장자리가 반쯤 칠해져 가는 선으로 보인다. */
function snap(win: AppWindow, r: DOMRect): api.Bounds {
  const k = win.devicePixelRatio || 1;
  const at = (v: number) => Math.round(v * k) / k;
  const x = at(r.left);
  const y = at(r.top);
  return { x, y, width: at(r.left + r.width) - x, height: at(r.top + r.height) - y };
}

/** 닫는 중인 웹뷰. 같은 탭이 다른 종류의 페이지로 바뀌면 다 닫힌 뒤에 새로 만든다. */
const closings = new Map<string, Promise<void>>();

const STATE_POLL_MS = 1000;
/** 자주 나는 연결 오류는 웹 엔진과 관계없이 같은 앱 문구를 쓴다. */
const KNOWN_FAILURES = new Set([-1001, -1003, -1004, -1005, -1009, -1200, -1202]);
/** COREWEBVIEW2_WEB_ERROR_STATUS → 같은 뜻의 browser.fail 키. */
const WEBVIEW2_FAILURES: Partial<Record<number, number>> = {
  1: 1202, // CertificateCommonNameIsIncorrect
  2: 1202, // CertificateExpired
  3: 1200, // ClientCertificateContainsErrors
  4: 1202, // CertificateRevoked
  5: 1202, // CertificateIsInvalid
  6: 1004, // ServerUnreachable
  7: 1001, // Timeout
  9: 1005, // ConnectionAborted
  10: 1005, // ConnectionReset
  11: 1009, // Disconnected
  12: 1004, // CannotConnect
  13: 1003, // HostNameNotResolved
};
function failureText(domain: string, code: number, message: string): string {
  const key = domain === 'WebView2' ? WEBVIEW2_FAILURES[code] : domain === 'NSURLErrorDomain' && KNOWN_FAILURES.has(code) ? -code : undefined;
  return key === undefined ? message : t(`browser.fail.${key}`);
}
/** 불러오는 동안은 진행 막대가 따라가게 더 자주 읽는다. */
const LOADING_POLL_MS = 100;
/** 다 불러온 뒤 끝까지 찬 막대를 보이는 시간. */
const BAR_DONE_MS = 250;

export function WebPage(props: {
  tabId: string;
  workspacePath: string;
  url: string;
  /** 주소 표시와 실제 로드 주소를 분리한다. 생략하면 url을 쓴다. */
  loadUrl?: string;
  display?: { value: string; icon: 'globe' | 'file' };
  extraRight?: JSX.Element;
  buildPrompt?: PickerOptions['build'];
  acceptPick?: PickerOptions['check'];
  pickNavigation?: () => number;
  hideStage?: boolean;
  candidates?: PickerOptions['candidates'];
  pickReady?: PickerOptions['ready'];
  onModeChange?: (agent: boolean) => void;
  onNavigationStart?: (url: string) => void;
  onNavigationFinished?: (url: string) => void;
  onPageChanged?: (url: string) => void;
  siteKey?: string;
  visible: boolean;
  focused: boolean;
  onSubmit: (text: string) => void;
  addressError?: string;
  /** 지금 주소·제목이 바뀌었다(탭 data에 남겨 앱을 다시 띄우면 그 주소로 되살린다). */
  onReport: (url: string, title: string) => void;
  /** 이동이 실패했다. 다시 열 주소를 주면(이을 수 있는 원격 포트) 실패 화면 대신 그리로 간다. */
  rescue?: (url: string) => Promise<string> | null;
  /** 웹 페이지가 눌려 초점을 얻었다(앱 화면은 웹뷰 위의 클릭을 받지 못한다). 이 탭·워크스페이스로 초점을 옮긴다. */
  onFocus?: () => void;
}) {
  // 탭 id와 처음 주소는 탭이 사는 동안 바뀌지 않는다(주소가 바뀌면 아래 effect가 따른다).
  const id = untrack(() => props.tabId);
  const firstUrl = untrack(() => props.loadUrl ?? props.url);
  let stage!: HTMLDivElement;
  /** 이 탭이 놓인 창. */
  const win = useWindow();

  const [web, setWeb] = createSignal<api.WebState>({ url: firstUrl, title: '', canGoBack: false, canGoForward: false, loading: true, progress: 0 });
  const [opened, setOpened] = createSignal(false);
  const [dead, setDead] = createSignal(false);
  const [failed, setFailed] = createSignal('');
  /** 마지막 이동이 실패했다(웹 엔진의 오류 문구와 열려던 주소). 다음 이동이 시작되면 걷는다. */
  const [loadFail, setLoadFail] = createSignal<{ message: string; url: string | null } | null>(null);
  /** 진행 막대(0~1). 불러오지 않을 때는 null. */
  const [bar, setBar] = createSignal<number | null>(null);
  /** 아래 모서리 모양. 분할이 바뀌면 자리도 바뀌므로 자리가 바뀔 때 다시 잰다. */
  let corners = { radius: 0, tail: false };

  /** 자리·보임 요청의 번호. 보임 effect가 돌 때마다 오르고 그 실행의 요청은 모두 같은 번호를 싣는다(백엔드는 작은 번호의 늦은 요청을 버린다). */
  let seq = 0;
  let disposed = false;
  let starting = false;
  let reportedUrl = firstUrl;
  let reportedTitle = '';
  let notifiedUrl: string | null = null;
  let lastBounds: api.Bounds | null = null;
  /** 페이지가 한 번이라도 그려졌다. 그 전에는 빈 웹뷰가 보이지 않게 구멍을 내지 않는다. */
  let painted = false;
  /** 백엔드가 웹뷰를 보이게 했다. */
  let raised = false;
  /** 웹뷰가 붙어 있는 창과, 거기로 옮기는 일. */
  let attached: AppWindow | null = null;
  let moving: Promise<void> = Promise.resolve();

  const candidates = createMemo(() => props.candidates?.() ?? webCandidates(state.sessions[props.workspacePath] ?? []));
  // 사이트별 배율(spec/02 6.3절). 웹뷰 배율은 이동해도 남으므로 사이트가 바뀌거나 값이 바뀔 때만 다시 건다.
  const site = () => props.siteKey ?? siteOf(web().url ?? reportedUrl);
  const zoom = () => zoomOf(site());
  let appliedZoom = 100;
  /** 페이지가 탭 자리 안에 놓인 곳과 배율(백엔드가 알린다). */
  const [layout, setLayout] = createSignal({ x: 0, y: 0, zoom: 1 });
  const tellPicker = (msg: { ab: 'mode'; mode: 'agent' | 'read' } | { ab: 'scale'; scale: number }) =>
    void api.call(id, 'agent', 'window.__abHost(msg)', { msg }).catch(() => undefined);
  const picker = createPicker({
    candidates,
    ready: () => opened() && !dead() && (props.pickReady?.() ?? true),
    onMode: (agent) => {
      props.onModeChange?.(agent);
      tellPicker({ ab: 'mode', mode: agent ? 'agent' : 'read' });
    },
    build: (session, el, note, picked) => props.buildPrompt ? props.buildPrompt(session, el, note, picked) : buildPagePrompt(web().url ?? reportedUrl, el, note, picked.ref ? { tab: agentTabId(id), ref: picked.ref } : undefined),
    check: (picked) => props.acceptPick?.(picked) ?? null,
    onSent: (session) => grant(id, { sessionId: session.sessionId }),
  });

  // 페이지가 보이는 배율을 짚기 스크립트에 알린다. 줄여 보여도 테두리 굵기가 같게 그린다.
  createEffect(() => {
    if (picker.agent()) tellPicker({ ab: 'scale', scale: layout().zoom });
  });

  const measure = (): api.Bounds => snap(untrack(win), stage.getBoundingClientRect());

  const shown = () => props.visible && opened() && !dead() && !failed() && !loadFail();

  async function refresh(): Promise<void> {
    if (!opened() || disposed) return;
    try {
      const next = await api.state(id);
      if (disposed) return;
      const oldHost = siteOf(web().url ?? reportedUrl);
      const newHost = siteOf(next.url ?? reportedUrl);
      if (oldHost && newHost && oldHost !== newHost) resetRecords(id);
      setWeb(next);
      if (next.url && next.url !== notifiedUrl) {
        notifiedUrl = next.url;
        props.onPageChanged?.(next.url);
      }
      if (next.url && /^https?:/i.test(next.url) && (next.url !== reportedUrl || next.title !== reportedTitle)) {
        reportedUrl = next.url;
        reportedTitle = next.title;
        props.onReport(next.url, next.title);
      }
    } catch {
      // 웹뷰가 막 닫히는 중이다.
    }
  }

  async function startOpen(): Promise<void> {
    if (starting || disposed) return;
    starting = true;
    try {
      const [script] = await Promise.all([worldScript(), api.subscribe(), closings.get(id)]);
      if (disposed) return;
      const measured = measure();
      const bounds = measured.width > 0 && measured.height > 0 ? measured : (lastBounds ?? { x: 0, y: 0, width: 1280, height: 800 });
      lastBounds = bounds;
      corners = cornersOf(stage);
      attached = untrack(win);
      // 페이지가 새 창으로 연 탭은 웹뷰가 이미 있다. 넘겨받아 이 자리에 맞춘다.
      if (api.takeBorn(id)) await api.move(id, windowIdOf(attached), corners.radius);
      else await api.open({ id, window: windowIdOf(attached), url: reportedUrl, bounds, visible: props.visible, radius: corners.radius, worldScript: script, pageScript: pageScript() });
      if (disposed) {
        void api.close(id).catch(() => undefined);
        return;
      }
      if (dead()) return;
      setOpened(true);
      markOpened(id);
      void refresh();
    } catch (e) {
      markGone(id);
      setFailed(e instanceof Error ? e.message : String(e));
    }
  }

  // 진행 막대: 불러오는 동안 진행률을 따르고(처음부터 조금 차 있게), 끝나면 끝까지 채운 뒤 걷는다. 실패면 바로 걷는다.
  let barTimer: ReturnType<typeof setTimeout> | undefined;
  createEffect(() => {
    const { loading, progress } = web();
    clearTimeout(barTimer);
    if (loadFail() || failed()) setBar(null);
    else if (loading) setBar(Math.max(0.1, progress));
    else if (untrack(bar) !== null) {
      setBar(1);
      barTimer = setTimeout(() => setBar(null), BAR_DONE_MS);
    }
  });
  onCleanup(() => clearTimeout(barTimer));

  createEffect(() => {
    const z = zoom();
    if (!opened() || dead() || z === appliedZoom) return;
    appliedZoom = z;
    void api.setZoom(id, z / 100).catch(() => undefined);
  });

  // 처음 보일 때 만든다(앱을 다시 띄워 되살린 탭은 보이기 전에는 웹뷰를 만들지 않는다).
  createEffect(() => {
    if ((props.visible || isAwake(id) || api.isBorn(id)) && !opened() && !failed()) void startOpen();
  });

  let poll: ReturnType<typeof setTimeout> | undefined;
  let schedulePoll = (): void => undefined;

  onMount(() => {
    void loadSiteZoom();
    // eslint-disable-next-line solid/reactivity -- 백엔드 이벤트 처리기라 신호는 그 순간 값을 읽는다(추적할 일이 아니다).
    const off = api.onEvents(id, (e) => {
      switch (e.type) {
        case 'load':
          if (e.phase === 'started') {
            picker.pageChanged();
            props.onNavigationStart?.(e.url);
            setLoadFail(null);
          } else {
            // 새 페이지의 짚기 스크립트는 꺼진 채로 시작한다.
            if (picker.agent()) {
              tellPicker({ ab: 'mode', mode: 'agent' });
              tellPicker({ ab: 'scale', scale: layout().zoom });
            }
            props.onNavigationFinished?.(e.url);
          }
          void refresh();
          break;
        case 'painted':
          painted = true;
          if (raised && lastBounds) setHole(win(), id, { ...lastBounds, ...corners });
          break;
        case 'navStart':
          setLoadFail(null);
          setWeb((w) => ({ ...w, loading: true, progress: 0 }));
          schedulePoll();
          break;
        case 'failed': {
          const again = e.url ? props.rescue?.(e.url) : null;
          if (again) {
            void again.then((url) => api.navigate(id, url)).catch(() => undefined);
            break;
          }
          setLoadFail({ message: failureText(e.domain, e.code, e.message), url: e.url ?? web().url ?? reportedUrl });
          picker.setAgent(false);
          void refresh();
          break;
        }
        case 'title':
          void refresh();
          break;
        case 'layout':
          setLayout({ x: e.x, y: e.y, zoom: e.zoom });
          break;
        case 'pressed':
          props.onFocus?.();
          break;
        case 'dead':
          markGone(id);
          painted = false;
          setDead(true);
          picker.setAgent(false);
          break;
        case 'world': {
          const m = e.msg as { ab?: string; ref?: unknown; type?: string; rec?: ConsoleRecord | NetworkRecord } | null;
          if (m?.type === 'rec' && m.rec) pushRecord(id, m.rec);
          else {
            const gate = { agent: picker.agent(), ready: opened() && !dead() };
            if (m?.ab === 'pick') {
              const got = acceptPick(gate, m);
              if (got) picker.pick({ ...got, nav: props.pickNavigation?.() ?? 0, ref: typeof m.ref === 'string' ? m.ref : undefined });
            } else if (m?.ab === 'rect') {
              const rect = acceptRect(gate, m);
              if (rect) picker.moveRect(rect);
            } else if (m?.ab === 'escape') picker.escape();
          }
          break;
        }
      }
    });
    // 보이는 동안 탭 자리의 사각형을 따라가고(분할·패널 폭 변화) 그 자리를 구멍으로 알린다.
    // 숨은 동안에는 루프를 멈춘다. 하는 일 없이 돌기만 해도 화면에 터미널이 있으면 창을 프레임마다 다시 합성한다(research 13 20절).
    let raf = 0;
    const tick = () => {
      raf = win().requestAnimationFrame(tick);
      const b = measure();
      if (!lastBounds || b.x !== lastBounds.x || b.y !== lastBounds.y || b.width !== lastBounds.width || b.height !== lastBounds.height) {
        lastBounds = b;
        corners = cornersOf(stage);
        void api.setBounds(id, b, seq).catch(() => undefined);
      }
      if (raised && painted) setHole(win(), id, { ...b, ...corners });
    };
    createEffect(() => {
      if (!shown()) return;
      const w = win();
      raf = w.requestAnimationFrame(tick);
      onCleanup(() => w.cancelAnimationFrame(raf));
    });
    // 상태 읽기: 보이는 동안 1초마다, 불러오는 동안은 0.1초마다.
    // eslint-disable-next-line solid/reactivity -- 타이머 처리기라 신호는 그 순간 값을 읽는다(추적할 일이 아니다).
    schedulePoll = () => {
      clearTimeout(poll);
      poll = setTimeout(
        () => {
          void (shown() || web().loading ? refresh() : Promise.resolve()).finally(() => {
            if (!disposed) schedulePoll();
          });
        },
        web().loading ? LOADING_POLL_MS : STATE_POLL_MS,
      );
    };
    schedulePoll();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && props.visible && props.focused) picker.escape();
    };
    onWindow('keydown', onKey);
    onCleanup(() => {
      off();
      clearTimeout(poll);
      schedulePoll = () => undefined;
    });
  });

  onCleanup(() => {
    disposed = true;
    // 자리 잡기를 기다리던 실행이 닫힌 뒤에 구멍을 내지 않게 한다. 닫힌 탭의 구멍은 지울 곳이 없어 화면에 계속 남는다.
    ++seq;
    raised = false;
    markGone(id);
    resetRecords(id);
    const closed = clearHole(id)
      .then(() => api.close(id))
      .catch(() => undefined)
      .finally(() => closings.get(id) === closed && closings.delete(id));
    closings.set(id, closed);
  });

  // 보임·가림. 이 실행 뒤에 다른 실행이 시작되면(빠른 탭 전환) 이 실행의 남은 일은 그만둔다 — 이미 숨긴 웹뷰를 뒤늦게 다시 보이지
  // 않게(백엔드도 번호가 작은 요청은 버린다). 숨기면 구멍도 걷는다.
  createEffect(() => {
    const visible = shown();
    const live = !visible && isLive(id);
    const w = win();
    const mine = ++seq;
    raised = false;
    if (!opened()) return;
    // 탭이 다른 창으로 옮겨 갔다. 웹뷰를 따라 옮긴다(페이지는 그대로다).
    if (w !== attached) {
      attached = w;
      const { radius } = cornersOf(stage);
      moving = Promise.all([moving, clearHole(id)]).then(() => api.move(id, windowIdOf(w), radius)).catch(() => undefined);
    }
    const ready = moving;
    if (!visible) {
      void Promise.all([ready, clearHole(id)])
        .then(() => (mine === seq ? api.setVisible(id, false, live, mine) : undefined))
        .catch(() => undefined);
      return;
    }
    void (async () => {
      await ready;
      if (mine !== seq) return;
      const b = measure();
      lastBounds = b;
      corners = cornersOf(stage);
      await api.setBounds(id, b, mine).catch(() => undefined);
      if (mine !== seq) return;
      await api.setVisible(id, true, false, mine).catch(() => undefined);
      if (mine !== seq) return;
      raised = true;
      if (painted) setHole(w, id, { ...b, ...corners });
    })();
  });

  // 주소 칸에서 다른 주소를 열었다(탭 data가 우리가 알린 값이 아니게 바뀌었다).
  createEffect(
    on(
      () => props.loadUrl ?? props.url,
      (url) => {
        if (url === reportedUrl) return;
        reportedUrl = url;
        if (opened()) void api.navigate(id, url).catch(() => undefined);
      },
      { defer: true },
    ),
  );

  const lock = () => picker.panelOpen();
  const nav = (fn: () => Promise<void>) => () => {
    if (!lock() && opened() && !dead()) void fn().catch(() => undefined);
  };
  const reloadDead = () => {
    setDead(false);
    void api.navigate(id, web().url ?? reportedUrl).then(() => { if (!disposed && !dead()) markOpened(id); }).catch(() => markGone(id));
  };
  /** 실패 화면의 다시 불러오기: 웹뷰는 앞 페이지에 있으므로 열려던 주소로 다시 간다. */
  const retryFailed = () => {
    const url = loadFail()?.url ?? web().url ?? reportedUrl;
    setLoadFail(null);
    void api.navigate(id, url).catch(() => undefined);
  };
  /** 실패 화면에서 뒤로: 웹뷰는 아직 앞 페이지에 있으므로 화면만 걷는다(Safari). */
  const back = () => {
    if (loadFail()) setLoadFail(null);
    else void api.history(id, -1).catch(() => undefined);
  };

  const placement = () => {
    const s = stage.getBoundingClientRect();
    const at = layout();
    const app = appZoom();
    return { frame: { left: at.x / app, top: at.y / app }, stage: { width: s.width, height: s.height }, zoom: (at.zoom / app) * 100 };
  };

  return (
    <>
      <AddressBar
        value={props.display?.value ?? loadFail()?.url ?? web().url ?? props.url}
        icon={props.display?.icon}
        progress={bar()}
        onSubmit={props.onSubmit}
        error={props.addressError}
        left={
          <>
            <span class="br-ib" classList={{ dis: lock() || (!web().canGoBack && !loadFail()) }} role="button" title={t('browser.back')} data-probe="browser.top.back" onClick={() => !lock() && opened() && !dead() && back()}>
              <BrowserIcon name="back" />
            </span>
            <span class="br-ib" classList={{ dis: lock() || !web().canGoForward }} role="button" title={t('browser.forward')} data-probe="browser.top.fwd" onClick={nav(() => api.history(id, 1))}>
              <BrowserIcon name="fwd" />
            </span>
            <span class="br-ib" classList={{ dis: lock() }} role="button" title={t('browser.reload')} data-probe="browser.top.reload" onClick={() => (loadFail() ? retryFailed() : nav(() => api.reload(id))())}>
              <Icon name="reload" size={15} />
            </span>
          </>
        }
        right={
          <>
            {props.extraRight}
            <Show when={zoom() !== 100}>
              <span class="br-zoom" role="button" title={t('browser.zoomReset')} data-probe="browser.top.zoom" onClick={() => void stepSiteZoom(site()!, 0)}>
                {zoom()}%
              </span>
            </Show>
            <span
              class="br-ib"
              classList={{ on: picker.agent(), dis: picker.locked() }}
              role="button"
              aria-pressed={picker.agent()}
              title={picker.candidates().length === 0 ? t('browser.noSession') : t('browser.pickElement')}
              data-pk="mode"
              data-probe="browser.top.target"
              onClick={() => picker.toggle()}
            >
              <BrowserIcon name="target" />
            </span>
            <MoreMenu tabId={id} />
          </>
        }
      />
      <Summary tabId={id} />
      <div class="br-stage" ref={stage} data-probe="browser.stage" style={{ display: props.hideStage ? 'none' : undefined }}>
        <Show when={!dead() && !failed() && loadFail()}>
          {(f) => (
            <div class="br-state" data-probe="browser.state" data-state="loadFailed">
              <div class="br-title">{t('browser.loadFailed')}</div>
              <div class="br-msg">{f().message}</div>
              <Show when={f().url}>
                <div class="br-msg br-url">{f().url}</div>
              </Show>
              <button type="button" class="br-btn" data-probe="browser.state.retry" onClick={retryFailed}>
                {t('browser.reloadPage')}
              </button>
            </div>
          )}
        </Show>
        <Show when={dead() || failed()}>
          <div class="br-state" data-probe="browser.state" data-state={dead() ? 'dead' : 'failed'}>
            <div class="br-msg">{dead() ? t('browser.dead') : t('browser.openFailed', [failed()])}</div>
            <Show when={dead()}>
              <button type="button" class="br-btn" data-probe="browser.state.retry" onClick={reloadDead}>
                {t('browser.reloadPage')}
              </button>
            </Show>
          </div>
        </Show>
        <AgentCursor tabId={id} visible={shown()} at={placement} />
        <PickLayer picker={picker} placement={placement} />
      </div>
    </>
  );
}
