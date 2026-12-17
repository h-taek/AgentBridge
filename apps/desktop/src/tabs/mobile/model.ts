// 모바일 탭의 계산(spec/02 6.3절, 목업 10 모바일). DOM·Solid 없이 두어 시험한다.
// 탭 하나는 워크스페이스 하나의 모바일 화면이다. 탭 id를 경로로 정해 워크스페이스마다 한 탭만 생기고, 고른 기기는 탭 상태에 저장한다.
import type { MenuItem } from '../../overlays';
import type { Tab } from '../../state/model';

export type Platform = 'ios' | 'android';
export type DeviceState = 'booted' | 'booting' | 'shutdown';

export interface DeviceInfo {
  id: string;
  name: string;
  state: DeviceState;
  /** 실제 기기(adb 시리얼이 식별자). 시뮬레이터·에뮬레이터는 아니다(UDID·AVD 이름이 식별자). */
  physical?: boolean;
}

export interface PlatformStatus {
  available: boolean;
  /** 못 쓸 때의 안내 종류: `xcode-missing` · `sdk-missing` · `not-macos` · `error`. */
  reason: string | null;
  devices: DeviceInfo[];
}

export interface DeviceList {
  ios: PlatformStatus;
  android: PlatformStatus;
}

/** 탭이 쥔 기기. Android는 시리얼이 바뀔 수 있어 이름(AVD 이름)으로도 다시 찾는다. */
export interface DeviceRef {
  platform: Platform;
  id: string;
  name?: string;
  /** 실제 기기인지(시리얼이 식별자). 모르면(옛 저장값) 없다. */
  physical?: boolean;
}

export interface MobileData {
  path: string;
  device?: DeviceRef;
}

export function mobileTabId(path: string): string {
  return `mobile:${path}`;
}

export function mobileTab(path: string, title: string): Tab {
  const data: MobileData = { path };
  return { id: mobileTabId(path), kind: 'mobile', title, data };
}

export function restoreMobileData(json: unknown): MobileData | null {
  const d = json as { path?: unknown; device?: Partial<DeviceRef> | null } | null;
  if (!d || typeof d.path !== 'string') return null;
  const device = d.device;
  if (device && (device.platform === 'ios' || device.platform === 'android') && typeof device.id === 'string') {
    return { path: d.path, device: {
        platform: device.platform,
        id: device.id,
        name: typeof device.name === 'string' ? device.name : undefined,
        physical: typeof device.physical === 'boolean' ? device.physical : undefined,
      },
    };
  }
  return { path: d.path };
}

// ─── 백엔드 스트림 메시지(`src-tauri/src/mobile/stream.rs`와 같은 규격) ───

export const TAG_STATUS = 1;
export const TAG_JPEG = 2;
export const TAG_META = 3;
export const TAG_CONFIG = 4;
export const TAG_KEY = 5;
export const TAG_DELTA = 6;

export interface StreamStatus {
  state: 'connecting' | 'downloading' | 'ended' | 'error';
  kind?: string;
  message?: string;
}

/** `[태그][내용]` 메시지를 가른다. 빈 메시지는 `null`이다. */
export function splitPacket(data: ArrayBuffer | Uint8Array): { tag: number; payload: Uint8Array } | null {
  const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
  if (bytes.length === 0) return null;
  return { tag: bytes[0], payload: bytes.subarray(1) };
}

export function parseStatus(payload: Uint8Array): StreamStatus | null {
  try {
    const v = JSON.parse(new TextDecoder().decode(payload)) as Partial<StreamStatus>;
    if (v.state === 'connecting' || v.state === 'downloading' || v.state === 'ended' || v.state === 'error') return v as StreamStatus;
  } catch {
    // 아래에서 null.
  }
  return null;
}

/**
 * H.264 설정 패킷(Annex-B의 SPS)에서 WebCodecs 코덱 문자열(`avc1.PPCCLL`)을 만든다. SPS(NAL 종류 7)를 못 찾으면 `null`이다.
 * 시작 코드는 `00 00 01`과 `00 00 00 01` 둘 다 받는다.
 */
export function avcCodecString(config: Uint8Array): string | null {
  for (let i = 0; i + 4 < config.length; i++) {
    if (config[i] === 0 && config[i + 1] === 0 && config[i + 2] === 1 && (config[i + 3] & 0x1f) === 7 && i + 6 < config.length) {
      const hex = (b: number) => b.toString(16).padStart(2, '0');
      return `avc1.${hex(config[i + 4])}${hex(config[i + 5])}${hex(config[i + 6])}`;
    }
  }
  return null;
}

// ─── 기기 고르기 ───

const PLATFORMS: Platform[] = ['ios', 'android'];

// 문구 키는 이어 붙이지 않고 표로 둔다(키가 코드에 글자 그대로 있어야 문구 시험이 쓰임과 빠짐을 본다).
const HEADER_KEY: Record<Platform, string> = { ios: 'mobile.menu.ios', android: 'mobile.menu.android' };
const STATE_KEY: Record<DeviceState, string> = {
  booted: 'mobile.menu.state.booted',
  booting: 'mobile.menu.state.booting',
  shutdown: 'mobile.menu.state.shutdown',
};
const REASON_KEY: Record<string, string> = {
  'xcode-missing': 'mobile.reason.xcode-missing',
  'sdk-missing': 'mobile.reason.sdk-missing',
  'not-macos': 'mobile.reason.not-macos',
  error: 'mobile.reason.error',
};

/** 못 쓰는 플랫폼의 사유 문구 키. 모르는 사유는 '목록을 못 읽음'으로 본다. */
export function reasonKey(reason: string | null): string {
  return REASON_KEY[reason ?? 'error'] ?? REASON_KEY.error;
}

/** 켜진 기기 중 첫째(iOS가 먼저). 없으면 `null`이다. */
export function pickDefaultDevice(list: DeviceList): DeviceRef | null {
  for (const platform of PLATFORMS) {
    const d = list[platform].devices.find((x) => x.state === 'booted');
    if (d) return { platform, id: d.id, name: d.name, physical: d.physical === true };
  }
  return null;
}

/**
 * 탭이 쥔 기기를 목록에서 찾는다. iOS는 UDID, 실제 Android 기기는 시리얼, 에뮬레이터는 AVD 이름이 식별자다. 에뮬레이터의 시리얼
 * (`emulator-5554`)은 포트 번호라 다시 켜면 다른 AVD의 것이 될 수 있어 지금 주소로만 쓰고 저장한 시리얼은 믿지 않는다.
 * 이름 없이 id만 저장된 옛 값은 id를 이름으로 본다(꺼진 AVD는 id가 곧 AVD 이름이다).
 */
export function resolveDevice(list: DeviceList | null, chosen: DeviceRef | undefined): { ref: DeviceRef; info: DeviceInfo } | null {
  if (!list || !chosen) return null;
  const devices = list[chosen.platform].devices;
  let info: DeviceInfo | undefined;
  if (chosen.platform === 'ios') info = devices.find((d) => d.id === chosen.id);
  else {
    const byPhysicalId = () => devices.find((d) => d.physical === true && d.id === chosen.id);
    const byAvdName = () => devices.find((d) => d.physical !== true && d.name === (chosen.name ?? chosen.id));
    // 실기기인지 아는 참조는 그 방식으로만 찾는다(실기기와 AVD의 이름이 같아도 섞이지 않는다). 모르는 옛 저장값만 둘 다 본다.
    info = chosen.physical === true ? byPhysicalId() : chosen.physical === false ? byAvdName() : (byPhysicalId() ?? byAvdName());
  }
  if (!info) return null;
  return { ref: { platform: chosen.platform, id: info.id, name: info.name, physical: info.physical === true }, info };
}

/** 끊긴 화면을 다시 붙이기까지의 간격(ms): 2 · 4 · 8초로 늘어 30초가 상한이다. `attempt`는 0부터. */
export function retryDelay(attempt: number): number {
  return Math.min(2000 * 2 ** attempt, 30_000);
}

const menuId = (platform: Platform, id: string) => `${platform}|${id}`;

export function parseMenuId(id: string): { platform: Platform; id: string } | null {
  const at = id.indexOf('|');
  const platform = id.slice(0, at);
  return at > 0 && (platform === 'ios' || platform === 'android') ? { platform, id: id.slice(at + 1) } : null;
}

/** 기기 이름 칸의 메뉴: iOS · Android 머리 아래 기기 목록과 상태, 지금 것에 체크. 못 쓰는 플랫폼은 사유 한 줄이다. */
export function deviceMenuItems(list: DeviceList, current: DeviceRef | undefined, t: (key: string) => string): MenuItem[] {
  const items: MenuItem[] = [];
  const currentRef = resolveDevice(list, current)?.ref;
  PLATFORMS.forEach((platform, i) => {
    if (i > 0) items.push({ separator: true });
    items.push({ header: t(HEADER_KEY[platform]) });
    const status = list[platform];
    if (!status.available) {
      items.push({ id: `unavailable|${platform}`, label: t(reasonKey(status.reason)), disabled: true });
      return;
    }
    if (status.devices.length === 0) {
      items.push({ id: `empty|${platform}`, label: t('mobile.menu.empty'), disabled: true });
      return;
    }
    for (const d of status.devices) {
      items.push({
        id: menuId(platform, d.id),
        label: d.name,
        keybinding: t(STATE_KEY[d.state]),
        checked: currentRef?.platform === platform && currentRef.id === d.id,
      });
    }
  });
  return items;
}
