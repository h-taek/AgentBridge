// 일반 웹 페이지(spec/02 6.3절 브라우저): 탭 자리에 붙인 자식 웹뷰(라벨 `browser-<탭 id>`)다. 계획 4.4절.
// - 탭 자리의 DOM 사각형을 따라가며 백엔드가 웹뷰의 위치·크기를 맞춘다. 탭이 가려지면 숨긴다. 처음 보일 때 만든다.
// - 오버레이(메뉴·확인 창·검색 창)나 짚기 패널·세션 선택 창이 웹뷰와 겹치면 웹뷰의 사진을 같은 자리에 깔고 웹뷰를 숨긴다. 닫히면 되돌린다.
// - 격리 공간에서 짚은 요소와 초점·기록 이벤트를 받는다.
// - 웹 프로세스가 죽으면 웹뷰를 숨기고 '다시 불러오기'를 안내한다.
// - 불러오는 동안 주소 칸 아래에 진행 막대를 그리고, 이동이 실패하면 웹뷰를 숨기고 '페이지를 열 수 없음'을 띄운다(spec/02 6.3절).
import { createEffect, createMemo, createSignal, on, onCleanup, onMount, Show, untrack, type JSX } from 'solid-js';
import { buildPagePrompt } from '@agentbridge/ui/payload';
import { t } from '../../i18n';
import { overlayCovers } from '../../overlays';
import { state } from '../../state/store';
import { AddressBar } from './AddressBar';
import * as api from './api';
import { BrowserIcon } from './icons';
import { Icon } from '../../ui/icons';
import { createPicker, type PickerOptions } from './picker';
import { PickLayer } from './PickLayer';
import { worldScript, pageScript } from './pickerScript';
import { agentTabId, grant, ownerOf } from './agent/owners';
import { pushRecord, resetRecords } from './agent/records';
import { approvalFor, noteNavigation, pickedOrigin } from './agent/approval';
import { dialogOf } from './agent/dialog';
import type { ConsoleRecord, NetworkRecord } from './page/format';
import { MoreMenu } from './MoreMenu';
import { Summary } from './agent/SummaryLine';
import { markOpened, markGone } from './live';
import { acceptPick, acceptRect, webCandidates } from './viewerModel';
import { loadSiteZoom, siteOf, stepSiteZoom, zoomOf } from './siteZoom';

/** 웹뷰의 아래쪽 모서리를 카드에 맞춘다: 무대의 조상 중 처음 모서리가 둥근 것의 반경. */
function cornerRadius(el: HTMLElement): number {
  for (let n: HTMLElement | null = el; n; n = n.parentElement) {
    const r = parseFloat(getComputedStyle(n).borderBottomLeftRadius);
    if (r > 0) return r;
  }
  return 0;
}

const STATE_POLL_MS = 1000;
/** 자주 나는 연결 오류(NSURLErrorDomain)는 앱 언어의 문구로 보인다. 나머지는 웹 엔진의 문구(시스템 언어)다. */
const KNOWN_FAILURES = new Set([-1001, -1003, -1004, -1005, -1009, -1200, -1202]);
function failureText(domain: string, code: number, message: string): string {
  return domain === 'NSURLErrorDomain' && KNOWN_FAILURES.has(code) ? t(`browser.fail.${-code}`) : message;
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
  /** 웹 페이지가 눌려 초점을 얻었다(앱 화면은 웹뷰 위의 클릭을 받지 못한다). 이 탭·워크스페이스로 초점을 옮긴다. */
  onFocus?: () => void;
}) {
  // 탭 id와 처음 주소는 탭이 사는 동안 바뀌지 않는다(주소가 바뀌면 아래 effect가 따른다).
  const id = untrack(() => props.tabId);
  const firstUrl = untrack(() => props.loadUrl ?? props.url);
  let stage!: HTMLDivElement;

  const [web, setWeb] = createSignal<api.WebState>({ url: firstUrl, title: '', canGoBack: false, canGoForward: false, loading: true, progress: 0 });
  const [opened, setOpened] = createSignal(false);
  const [dead, setDead] = createSignal(false);
  const [failed, setFailed] = createSignal('');
  /** 마지막 이동이 실패했다(웹 엔진의 오류 문구와 열려던 주소). 다음 이동이 시작되면 걷는다. */
  const [loadFail, setLoadFail] = createSignal<{ message: string; url: string | null } | null>(null);
  /** 진행 막대(0~1). 불러오지 않을 때는 null. */
  const [bar, setBar] = createSignal<number | null>(null);
  const [shot, setShot] = createSignal<string | null>(null);
  let lastShot: string | null = null;
  // 오버레이가 웹뷰와 실제로 겹치는가(메뉴·팝오버·알림은 자기 사각형, 확인 창·검색 창은 창 전체). 겹칠 때만 사진으로 바꾼다.
  const [overlaps, setOverlaps] = createSignal(false);

  /** 자리·보임 요청의 번호. 보임 effect가 돌 때마다 오르고 그 실행의 요청은 모두 같은 번호를 싣는다(백엔드는 작은 번호의 늦은 요청을 버린다). */
  let seq = 0;
  let disposed = false;
  let starting = false;
  let reportedUrl = firstUrl;
  let reportedTitle = '';
  let notifiedUrl: string | null = null;
  let lastBounds: api.Bounds | null = null;

  const candidates = createMemo(() => props.candidates?.() ?? webCandidates(state.sessions[props.workspacePath] ?? []));
  // 사이트별 배율(spec/02 6.3절). 웹뷰 배율은 이동해도 남으므로 사이트가 바뀌거나 값이 바뀔 때만 다시 건다.
  const site = () => props.siteKey ?? siteOf(web().url ?? reportedUrl);
  const zoom = () => zoomOf(site());
  let appliedZoom = 100;
  const picker = createPicker({
    candidates,
    ready: () => opened() && !dead() && (props.pickReady?.() ?? true),
    onMode: (agent) => {
      props.onModeChange?.(agent);
      void api.call(id, 'agent', 'window.__abHost(msg)', { msg: { ab: 'mode', mode: agent ? 'agent' : 'read' } }).catch(() => undefined);
    },
    build: (session, el, note, picked) => props.buildPrompt ? props.buildPrompt(session, el, note, picked) : buildPagePrompt(web().url ?? reportedUrl, el, note, picked.ref ? { tab: agentTabId(id), ref: picked.ref } : undefined),
    check: (picked) => props.acceptPick?.(picked) ?? null,
    onSent: (session) => { grant(id, { sessionId: session.sessionId }); pickedOrigin(id, web().url ?? reportedUrl); },
  });

  const measure = (): api.Bounds => {
    const r = stage.getBoundingClientRect();
    return { x: r.left, y: r.top, width: r.width, height: r.height };
  };

  /** 웹뷰와 겹쳐 가리는 것이 있다. 가려진 동안은 사진을 깐다. */
  const covered = () => overlaps() || !!dialogOf(id) || !!approvalFor(id) || picker.panelOpen() || picker.picker() !== '';
  const shown = () => props.visible && opened() && !dead() && !failed() && !loadFail();

  async function refresh(): Promise<void> {
    if (!opened() || disposed) return;
    try {
      const next = await api.state(id);
      if (disposed) return;
      const oldHost = siteOf(web().url ?? reportedUrl);
      const newHost = siteOf(next.url ?? reportedUrl);
      if (oldHost && newHost && oldHost !== newHost) resetRecords(id);
      if (next.url) noteNavigation(id, next.url);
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
      const [script] = await Promise.all([worldScript(), api.subscribe()]);
      if (disposed) return;
      const measured = measure();
      const bounds = measured.width > 0 && measured.height > 0 ? measured : (lastBounds ?? { x: 0, y: 0, width: 1280, height: 800 });
      lastBounds = bounds;
      await api.open({ id, url: reportedUrl, bounds, visible: props.visible, radius: cornerRadius(stage), worldScript: script, pageScript: pageScript() });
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
    if ((props.visible || ownerOf(id) !== undefined) && !opened() && !failed()) void startOpen();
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
            noteNavigation(id, e.url);
            picker.pageChanged();
            props.onNavigationStart?.(e.url);
            setLoadFail(null);
          } else props.onNavigationFinished?.(e.url);
          void refresh();
          break;
        case 'navStart':
          setLoadFail(null);
          setWeb((w) => ({ ...w, loading: true, progress: 0 }));
          schedulePoll();
          break;
        case 'failed':
          setLoadFail({ message: failureText(e.domain, e.code, e.message), url: e.url ?? web().url ?? reportedUrl });
          picker.setAgent(false);
          void refresh();
          break;
        case 'title':
          void refresh();
          break;
        case 'dead':
          markGone(id);
          setDead(true);
          picker.setAgent(false);
          break;
        case 'world': {
          const m = e.msg as { ab?: string; ref?: unknown; type?: string; rec?: ConsoleRecord | NetworkRecord } | null;
          if (m?.type === 'rec' && m.rec) pushRecord(id, m.rec);
          else if (m?.ab === 'focus') props.onFocus?.();
          else {
            const gate = { agent: picker.agent(), ready: opened() && !dead() };
            if (m?.ab === 'pick') {
              const got = acceptPick(gate, m);
              if (got) picker.pick({ ...got, nav: props.pickNavigation?.() ?? 0, ref: typeof m.ref === 'string' ? m.ref : undefined });
              picker.disarm();
            } else if (m?.ab === 'rect') {
              const rect = acceptRect(gate, m);
              if (rect) picker.moveRect(rect);
            } else if (m?.ab === 'escape') picker.escape();
          }
          break;
        }
      }
    });
    // 보이는 동안 탭 자리의 사각형을 따라가고(분할·패널 폭 변화), 주소 칸을 맞춘다(페이지 안 이동은 로드 이벤트가 없다).
    let raf = 0;
    const tick = () => {
      raf = requestAnimationFrame(tick);
      if (!shown()) return;
      const b = measure();
      // 알림·메뉴가 뜬 채 웹뷰나 오버레이가 움직여 겹침이 달라지는 경우를 따라간다.
      setOverlaps(overlayCovers(b));
      if (covered()) return;
      if (!lastBounds || b.x !== lastBounds.x || b.y !== lastBounds.y || b.width !== lastBounds.width || b.height !== lastBounds.height) {
        lastBounds = b;
        void api.setBounds(id, b, seq).catch(() => undefined);
      }
    };
    raf = requestAnimationFrame(tick);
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
    document.addEventListener('keydown', onKey);
    onCleanup(() => {
      off();
      cancelAnimationFrame(raf);
      clearTimeout(poll);
      schedulePoll = () => undefined;
      document.removeEventListener('keydown', onKey);
    });
  });

  onCleanup(() => {
    disposed = true;
    markGone(id);
    resetRecords(id);
    void api.close(id).catch(() => undefined);
  });

  // 오버레이가 웹뷰 자리와 겹치는지는 오버레이가 바뀔 때마다 다시 본다.
  createEffect(() => {
    if (!shown()) {
      setOverlaps(false);
      return;
    }
    setOverlaps(overlayCovers(measure()));
  });

  // 보임·가림. 가려지면 사진을 먼저 깔고 웹뷰를 숨기고, 다시 보이면 웹뷰를 보이고 사진을 걷는다. 이 실행 뒤에 다른 실행이 시작되면(빠른 탭 전환)
  // 이 실행의 남은 일은 그만둔다 — 이미 숨긴 웹뷰를 뒤늦게 다시 보이지 않게(백엔드도 번호가 작은 요청은 버린다).
  createEffect(() => {
    const visible = shown();
    const cover = covered();
    const mine = ++seq;
    if (!opened()) return;
    if (!visible) {
      void api.setVisible(id, false, mine).catch(() => undefined);
      setShot(null);
      return;
    }
    if (cover) {
      void (async () => {
        let timer: ReturnType<typeof setTimeout> | undefined;
        const url = await Promise.race([
          api.snapshot(id).then((data) => `data:image/png;base64,${data}`, () => null),
          new Promise<null>((resolve) => { timer = setTimeout(() => resolve(null), 300); }),
        ]);
        clearTimeout(timer);
        if (mine !== seq) return;
        if (url !== null) lastShot = url;
        setShot(url ?? lastShot);
        await api.setVisible(id, false, mine).catch(() => undefined);
      })();
      return;
    }
    void (async () => {
      const b = measure();
      lastBounds = b;
      await api.setBounds(id, b, mine).catch(() => undefined);
      if (mine !== seq) return;
      await api.setVisible(id, true, mine).catch(() => undefined);
      if (mine === seq) setShot(null);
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
    return { frame: { left: 0, top: 0 }, stage: { width: s.width, height: s.height }, zoom: 100 };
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
        <Show when={shot()}>
          <img class="br-shot" src={shot()!} alt="" data-probe="browser.shot" />
        </Show>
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
        <PickLayer picker={picker} placement={placement} />
      </div>
    </>
  );
}
