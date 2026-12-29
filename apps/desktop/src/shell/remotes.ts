// 붙인 원격 호스트를 화면에 잇는다(spec/02 6.12절): 붙으면 그 core에 화면을 붙이고, 못 붙으면 이유를 알리고, 목록에서 빠지면 그 프로젝트를 없앤다.
import { createEffect, createRoot, on } from 'solid-js';
import { dropLink, openLink } from '../core/client';
import { connectHost, onHostReady, onHostState, savedHosts, startDevices, type HostState } from '../core/devices';
import { deviceOf, LOCAL } from '../core/ref';
import { t } from '../i18n';
import { overlayState, toast } from '../overlays';
import { forgetDevice, restored, state } from '../state/store';

/** 연결 실패의 문구. 알릴 것이 아니면 null(탭의 띠와 아이콘이 보인다). */
export function failureText(s: HostState): string | null {
  const d = s.data ?? {};
  switch (s.reason) {
    case 'unreachable':
      return [t('remote.fail.unreachable', [s.host]), d.detail].filter(Boolean).join('\n');
    case 'auth':
    case 'login-needed':
    case 'host-key-changed':
    case 'app-missing':
    case 'app-launch':
      return t(`remote.fail.${s.reason}`, [s.host]);
    case 'same-device':
      return d.as ? t('remote.fail.same-device', [s.host, d.as]) : t('remote.fail.this-device', [s.host]);
    case 'version': {
      const [theirs, mine] = [d.version || '?', d.mine ?? ''];
      const older = theirs.localeCompare(mine, undefined, { numeric: true }) < 0 ? s.host : t('remote.thisDevice');
      return t('remote.fail.version', [mine, s.host, theirs, older]);
    }
    default:
      return null;
  }
}

export function startRemotes(): () => void {
  return createRoot((dispose) => {
    // 저절로 되풀이하는 같은 실패는 한 번만 알린다.
    const told = new Map<string, { reason?: string; message: string }>();
    /** 다시 붙었거나 다시 해 보거나 목록에서 뺀 호스트의 실패 알림을 걷는다. */
    const settle = (host: string) => {
      const message = told.get(host)?.message;
      told.delete(host);
      if (message) for (const x of overlayState.toasts()) if (x.message === message) x.resolve(null);
    };
    const offs = [
      onHostReady(openLink),
      onHostState((s) => {
        if (s.state === 'ready' || (s.state === 'connecting' && s.byUser)) settle(s.host);
        const message = s.state === 'offline' ? failureText(s) : null;
        if (!message || told.get(s.host)?.reason === s.reason) return;
        settle(s.host);
        told.set(s.host, { reason: s.reason, message });
        const actions = s.reason === 'login-needed' ? [{ id: 'connect', label: t('remote.reconnect') }] : [];
        void toast({ kind: 'warn', message, actions }).then((pick) => {
          if (pick === 'connect') void connectHost(s.host);
        });
      }),
    ];
    // 목록에서 뺀 호스트의 프로젝트와 탭을 없앤다. 창 복원과 호스트 목록이 모두 온 뒤에만 견준다.
    let known = false;
    void startDevices()
      .then(() => (known = true))
      .catch(() => undefined);
    createEffect(
      on(savedHosts, (hosts, before) => {
        for (const h of before ?? []) {
          if (hosts.some((x) => x.name === h.name)) continue;
          dropLink(h.name);
          settle(h.name);
        }
      }),
    );
    createEffect(() => {
      if (!restored()) return;
      const saved = new Set(savedHosts().map((h) => h.name));
      const gone = new Set(state.listed.map(deviceOf).filter((d) => d !== LOCAL && !saved.has(d)));
      queueMicrotask(() => {
        if (known) for (const d of gone) if (!savedHosts().some((h) => h.name === d)) forgetDevice(d);
      });
    });
    return () => {
      offs.forEach((off) => off());
      dispose();
    };
  });
}
