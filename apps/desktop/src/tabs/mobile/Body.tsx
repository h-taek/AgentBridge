// 모바일 탭 몸체(spec/02 6.3절, 목업 10 모바일). 머리 줄(기기 이름 칸 · 연결 상태 · 다시 시작 · 홈 · 전원)과 가운데 화면이다.
// 화면에는 입력을 두지 않는다 — 에이전트가 `xcrun simctl`·`adb`로 조작한다. 기기 이름 칸은 Orca처럼 고르기 칸이다: 누르면 iOS ·
// Android 기기 목록이 메뉴로 뜨고, 꺼진 기기를 고르면 켠다. 탭을 열면 켜진 첫 기기(iOS 먼저)를 붙이고, 고른 기기는 탭 상태에 저장한다.
//
// 기기 목록은 탭이 보이는 동안 2초마다 다시 읽는다(켜짐·꺼짐이 바뀌면 스트림을 새로 열거나 멈춘다). 탭이 가려지면 스트림을 멈추고
// 목록 읽기도 쉰다.
import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, untrack } from 'solid-js';
import { hostOs, path as paths } from '@ergane/ui/platform';
import { errorSentence, t } from '../../i18n';
import { openMenu, toast } from '../../overlays';
import type { Tab } from '../../state/model';
import { online } from '../../core/devices';
import { deviceOf, LOCAL, pathOf } from '../../core/ref';
import { findTab } from '../../state/actions';
import { errorText, setTabData, state } from '../../state/store';
import { Chevron } from '../../ui/chevron';
import { HeadRow } from '../../ui/controls';
import { Icon } from '../../ui/icons';
import * as api from './api';
import {
  TAG_CONFIG,
  TAG_DELTA,
  TAG_JPEG,
  TAG_KEY,
  TAG_STATUS,
  deviceMenuItems,
  parseMenuId,
  parseStatus,
  pickDefaultDevice,
  reasonKey,
  resolveDevice,
  retryDelay,
  splitPacket,
  type DeviceList,
  type DeviceRef,
  type MobileData,
} from './model';
import { FrameRenderer, hasWebCodecs } from './render';
import './mobile.css';

const POLL_MS = 2000;
type Phase = 'connecting' | 'downloading' | 'live' | 'ended' | 'error';

export function MobileBody(props: { tab: Tab & { data: MobileData }; visible: boolean; focused: boolean }) {
  const [list, setList] = createSignal<DeviceList | null>(null);
  const [phase, setPhase] = createSignal<Phase>('connecting');
  const [failure, setFailure] = createSignal('');
  const [size, setSize] = createSignal<{ width: number; height: number } | null>(null);
  const [retry, setRetry] = createSignal(0);
  // 다시 붙기: 같은 기기에서 연달아 실패하면 간격이 늘고(2·4·8초, 상한 30초) 화면이 한 번 그려지면 처음으로 돌아간다.
  let attempt = 0;
  let attemptKey: string | null = null;
  let canvas!: HTMLCanvasElement;
  let nameButton!: HTMLButtonElement;

  // 그 워크스페이스의 기기에 붙은 시뮬레이터 · 에뮬레이터를 본다. 탭은 다른 기기로 옮기지 않는다.
  const workspacePath = untrack(() => findTab(state, props.tab.id)?.path ?? '');
  const host = deviceOf(workspacePath);
  const os = host === LOCAL ? hostOs : paths.isWindows(pathOf(workspacePath)) ? 'windows' : 'macos';
  const chosen = () => props.tab.data.device;
  const current = createMemo(() => resolveDevice(list(), chosen()));

  // ─── 기기 목록 ───
  let readSeq = 0;
  const refresh = async () => {
    const mine = ++readSeq;
    try {
      const next = await api.devices(host);
      if (mine === readSeq) setList(next);
    } catch {
      // 다음 읽기에서 다시 본다.
    }
  };
  createEffect(() => {
    if (!props.visible) return;
    void refresh();
    const timer = setInterval(() => void refresh(), POLL_MS);
    onCleanup(() => clearInterval(timer));
  });

  // 기기를 아직 안 골랐으면 켜진 첫 기기를 붙인다(없으면 안내를 보이고, 켜지는 대로 붙는다).
  createEffect(() => {
    const l = list();
    if (!l || chosen()) return;
    const pick = pickDefaultDevice(l);
    if (pick) setTabData(props.tab.id, { ...untrack(() => props.tab.data), device: pick });
  });

  // ─── 화면 스트림 ───
  const streamKey = createMemo(() => {
    const c = current();
    return props.visible && online(host) && c && c.info.state === 'booted' ? `${c.ref.platform}|${c.ref.id}` : null;
  });
  createEffect(
    on([streamKey, retry], ([key]) => {
      setSize(null);
      if (key !== attemptKey) {
        attemptKey = key;
        attempt = 0;
      }
      if (key === null) return;
      const ref = untrack(() => current()!.ref);
      setPhase('connecting');
      setFailure('');
      let retryTimer: ReturnType<typeof setTimeout> | undefined;
      // 실패·끊김은 다시 붙는다. 첫 실패에 타이머를 하나만 걸고, 다시 붙거나 정리하기 전에 오는 다른 오류는 시각을 미루지 않는다
      // (오류가 계속 와도 재연결이 일어난다).
      const scheduleRetry = () => {
        if (retryTimer !== undefined) return;
        retryTimer = setTimeout(() => setRetry((n) => n + 1), retryDelay(attempt++));
      };
      // `permanent`: 다시 해도 소용없는 오류(설치 필요·WebCodecs 없음)는 다시 붙지 않는다.
      const fail = (message: string, permanent = false) => {
        setFailure(message);
        setPhase('error');
        if (!permanent) scheduleRetry();
      };
      const renderer = new FrameRenderer(canvas, {
        onFrame: (width, height) => {
          attempt = 0;
          setSize({ width, height });
          setPhase('live');
        },
        onError: (message) => fail(t('mobile.err.decode', [message])),
      });
      const handle = api.startStream(
          host,
        props.tab.id,
        ref,
        (data) => {
          const packet = splitPacket(data);
          if (!packet) return;
          switch (packet.tag) {
            case TAG_STATUS: {
              const status = parseStatus(packet.payload);
              if (!status) return;
              if (status.state === 'connecting' || status.state === 'downloading') {
                setPhase((p) => (p === 'live' ? p : status.state));
              } else if (status.state === 'ended') {
                setPhase('ended');
                scheduleRetry();
              } else if (status.kind === 'tool-missing') {
                fail(t(reasonKey('sdk-missing')), true);
              } else {
                fail(t('mobile.err.failed', [errorSentence(status.kind ?? 'failed', status.message ?? '', status.text)]));
              }
              return;
            }
            case TAG_JPEG:
              renderer.jpeg(packet.payload);
              return;
            case TAG_CONFIG:
            case TAG_KEY:
            case TAG_DELTA:
              if (!hasWebCodecs()) {
                fail(t('mobile.err.webcodecs'), true);
                return;
              }
              if (packet.tag === TAG_CONFIG) renderer.h264Config(packet.payload);
              else renderer.h264Frame(packet.tag === TAG_KEY, packet.payload);
          }
        },
        (e) => fail(t('mobile.err.failed', [errorText(e)]), (e as { kind?: string }).kind === 'tool-missing'),
      );
      onCleanup(() => {
        clearTimeout(retryTimer);
        handle.stop();
        renderer.dispose();
      });
    }),
  );

  // ─── 머리 줄 ───
  const act = async (label: string, run: () => Promise<void>) => {
    try {
      await run();
    } catch (e) {
      toast({ kind: 'error', message: t('mobile.err.action', [label, errorText(e)]) });
    }
    void refresh();
  };
  const ready = () => current()?.info.state === 'booted';

  const openPicker = async () => {
    const l = list();
    if (!l) return;
    const picked = await openMenu(nameButton.getBoundingClientRect(), deviceMenuItems(l, chosen(), t), {
      minWidth: 240,
      returnFocus: nameButton,
      probe: 'mobile-device',
    });
    const target = picked === null ? null : parseMenuId(picked);
    const info = target && l[target.platform].devices.find((d) => d.id === target.id);
    if (!target || !info) return;
    const ref: DeviceRef = { platform: target.platform, id: info.id, name: info.name };
    setTabData(props.tab.id, { ...props.tab.data, device: ref });
    if (info.state === 'shutdown') await act(t('mobile.act.boot'), () => api.boot(host, ref));
    else void refresh();
  };

  const statusText = () => {
    const c = current();
    if (!c) return '';
    if (c.info.state === 'booting') return t('mobile.status.booting');
    if (c.info.state === 'shutdown') return t('mobile.status.shutdown');
    switch (phase()) {
      case 'live':
        return t('mobile.status.live');
      case 'downloading':
        return t('mobile.status.downloading');
      case 'ended':
        return t('mobile.status.ended');
      case 'error':
        return t('mobile.status.error');
      default:
        return t('mobile.status.connecting');
    }
  };

  /** 가운데에 보일 안내. 화면이 나오면 없다. */
  const message = (): { text: string; lines?: string[]; probe: string } | null => {
    const l = list();
    if (!l) return null;
    const c = current();
    if (!c) {
      if (!l.ios.available && !l.android.available) {
        const reasons = [l.ios, l.android].map((p) => t(reasonKey(p.reason), undefined, os));
        return { text: t('mobile.state.install'), lines: [...reasons, t('mobile.state.installHint', undefined, os)], probe: 'mobile.state' };
      }
      return { text: t('mobile.state.none'), probe: 'mobile.state' };
    }
    if (c.info.state === 'shutdown') return { text: t('mobile.state.shutdown'), probe: 'mobile.state' };
    if (c.info.state === 'booting') return { text: t('mobile.state.booting'), probe: 'mobile.state' };
    switch (phase()) {
      case 'live':
        return null;
      case 'downloading':
        return { text: t('mobile.state.downloading'), probe: 'mobile.state' };
      case 'ended':
        return { text: t('mobile.state.ended'), probe: 'mobile.state' };
      case 'error':
        return { text: failure(), probe: 'mobile.state' };
      default:
        return { text: t('mobile.state.connecting'), probe: 'mobile.state' };
    }
  };
  const showScreen = () => phase() === 'live' && ready() && size() !== null;

  return (
    <div class="mob-root" data-probe="mobile.body" data-visible={props.visible} data-focused={props.focused}>
      <HeadRow class="mob-bar">
        <span class="mob-icon" data-probe="mobile.icon">
          <Icon name="phone" size={15} />
        </span>
        <button type="button" class="mob-name" ref={nameButton} data-probe="mobile.device" onClick={() => void openPicker()}>
          <b>{chosen()?.name ?? t('mobile.noDevice')}</b>
          <Chevron dir="down" kind="dropdown" />
        </button>
        <span class="mob-dim" data-probe="mobile.status">
          {statusText()}
        </span>
        <span class="mob-sp" />
        <button
          type="button"
          class="mob-ib"
          title={t('mobile.restart')}
          aria-label={t('mobile.restart')}
          data-probe="mobile.restart"
          disabled={!ready()}
          onClick={() => void act(t('mobile.restart'), () => api.restart(host, current()!.ref))}
        >
          <Icon name="reload" size={15} />
        </button>
        <button
          type="button"
          class="mob-ib"
          title={t('mobile.home')}
          aria-label={t('mobile.home')}
          data-probe="mobile.home"
          disabled={!ready()}
          onClick={() => void act(t('mobile.home'), () => api.home(host, current()!.ref))}
        >
          <Icon name="home" size={15} />
        </button>
        <button
          type="button"
          class="mob-ib"
          title={t('mobile.power')}
          aria-label={t('mobile.power')}
          data-probe="mobile.power"
          disabled={!ready()}
          onClick={() => void act(t('mobile.power'), () => api.power(host, current()!.ref))}
        >
          <Icon name="power" size={15} />
        </button>
      </HeadRow>
      <div class="mob-stage" data-probe="mobile.stage">
        <div
          class="mob-phone"
          data-probe="mobile.phone"
          hidden={!showScreen()}
          style={size() ? { 'aspect-ratio': `${size()!.width} / ${size()!.height}` } : undefined}
        >
          <canvas ref={canvas} data-probe="mobile.screen" aria-label={chosen()?.name ?? t('mobile.tab.title')} />
        </div>
        <Show when={message()}>
          {(m) => (
            <div class="mob-state" data-probe={m().probe}>
              <div>{m().text}</div>
              <For each={m().lines ?? []}>{(line) => <div class="mob-hint">{line}</div>}</For>
            </div>
          )}
        </Show>
      </div>
    </div>
  );
}
