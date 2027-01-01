import { path as paths } from '@ergane/ui/platform';
// core notice → 알림(spec/03 5.5절). 문장과 단추 이름은 공용 사전으로 만들고(5.1절), 화면은 같은 알림을 연결마다 한 번만 보인다.
// '다시 표시 안 함'(mute) 단추는 core에 알리고 그 종류를 앱 설정 mutedNotices에 남긴다. settings-invalid의 '파일 열기'는
// core 설정 파일을 편집기 탭으로 연다. 앱 저장소 파일이 깨져 옮긴 것도 여기서 알린다.
import { actionLabel, noticeMessage } from '@ergane/ui/messages';
import type { NoticeEvent, NoticeKind } from '@ergane/ui/protocol';
import { onStoreBroken, readAppSettings, writeAppSettings } from '../app_store/api';
import { noticeAction, on } from '../core/client';
import { homeOf } from '../core/home';
import { LOCAL, refOf, type Device } from '../core/ref';
import { call } from '../invoke';
import { language, t } from '../i18n';
import { toast, type ToastOptions } from '../overlays';
import { openFileTab } from '../state/store';

/** core protocol notice_action_id. */
export const MUTE_ACTION = 'mute';
export const OPEN_FILE_ACTION = 'open-file';

const LEVEL: Partial<Record<NoticeKind, ToastOptions['kind']>> = {
  'refine-fallback': 'warn',
  'refine-failed': 'info',
  'refine-no-candidate': 'warn',
  'launch-args-dropped': 'warn',
  'cli-not-found': 'warn',
  'rename-failed': 'warn',
  'codex-hooks-trust': 'info',
  'hook-failed': 'warn',
  'orphan-trees-cleaned': 'info',
  'settings-invalid': 'warn',
  'recovery-failed': 'error',
};

/** 이미 본 알림을 연결(epoch)마다 센다. 새 core는 번호를 처음부터 다시 센다. */
export class NoticeSeen {
  private epoch = -1;
  private ids = new Set<string>();
  /** 처음 보는 알림이면 true(그리고 본 것으로 적는다). */
  first(epoch: number, noticeId: string): boolean {
    if (epoch !== this.epoch) {
      this.epoch = epoch;
      this.ids = new Set();
    }
    if (this.ids.has(noticeId)) return false;
    this.ids.add(noticeId);
    return true;
  }
}

/** 알림을 어떻게 보일지. 이미 본 알림이거나 끈 종류면 null. */
export function planNotice(n: NoticeEvent, epoch: number, seen: NoticeSeen, muted: readonly string[]): ToastOptions | null {
  if (muted.includes(n.kind) || !seen.first(epoch, n.noticeId)) return null;
  return { kind: LEVEL[n.kind] ?? 'info', message: noticeMessage(language(), n), actions: (n.actions ?? []).map((a) => ({ ...a, label: actionLabel(language(), a) })) };
}

async function mute(kind: NoticeKind): Promise<void> {
  const settings = await readAppSettings();
  if (settings.mutedNotices.includes(kind)) return;
  await writeAppSettings({ ...settings, mutedNotices: [...settings.mutedNotices, kind] });
}

async function openCoreSettings(device: Device): Promise<void> {
  const root = device === LOCAL ? await call<string>('core_link_root') : `${homeOf(device) ?? ''}/ergane`;
  openFileTab(refOf(device, paths.join(root, 'settings.json')));
}

export function startNotices(): () => void {
  // 알림 번호와 연결 번호는 기기마다 따로 센다.
  const seenOn = new Map<Device, NoticeSeen>();
  const off = on('notice', (n, epoch, device = LOCAL) => {
    const seen = seenOn.get(device) ?? new NoticeSeen();
    seenOn.set(device, seen);
    void (async () => {
      let muted: string[] = [];
      try {
        muted = (await readAppSettings()).mutedNotices;
      } catch {
        // 설정을 못 읽으면 끈 종류가 없는 것으로 본다.
      }
      const plan = planNotice(n, epoch, seen, muted);
      if (!plan) return;
      const choice = await toast(device === LOCAL ? plan : { ...plan, message: `${device}: ${plan.message}` });
      if (choice === null) return;
      if (choice === MUTE_ACTION) await mute(n.kind).catch(() => undefined);
      noticeAction(epoch, n.noticeId, choice, device);
      if (choice === OPEN_FILE_ACTION || n.kind === 'settings-invalid') await openCoreSettings(device).catch(() => undefined);
    })();
  });
  const offBroken = onStoreBroken((b) => {
    void toast({
      kind: 'warn',
      message: b.file ? t('shell.store.broken', [b.name, b.file]) : t('shell.store.brokenNotMoved', [b.name, b.error ?? '']),
    });
  });
  return () => {
    off();
    offBroken();
  };
}
