// 모바일 탭의 계산: 스트림 메시지 읽기, 기기 고르기, 기기 메뉴.
import { describe, expect, it } from 'vitest';
import {
  avcCodecString,
  deviceMenuItems,
  parseMenuId,
  parseStatus,
  pickDefaultDevice,
  resolveDevice,
  restoreMobileData,
  splitPacket,
  type DeviceList,
} from './model';

const t = (key: string) => key;
const list = (over: Partial<DeviceList> = {}): DeviceList => ({
  ios: { available: true, reason: null, devices: [] },
  android: { available: true, reason: null, devices: [] },
  ...over,
});

describe('stream messages', () => {
  // 잡는 결함: 상태 메시지의 첫 바이트(태그)를 내용에 섞어 JSON이 깨지거나, 모르는 상태를 받아들여 화면이 이상한 단계로 간다.
  it('splits the tag from the payload and reads only known statuses', () => {
    const json = new TextEncoder().encode('{"state":"error","kind":"tool-missing","message":"adb"}');
    const bytes = new Uint8Array([1, ...json]);
    const packet = splitPacket(bytes.buffer)!;
    expect(packet.tag).toBe(1);
    expect(parseStatus(packet.payload)).toEqual({ state: 'error', kind: 'tool-missing', message: 'adb' });
    expect(parseStatus(new TextEncoder().encode('{"state":"dancing"}'))).toBeNull();
    expect(splitPacket(new Uint8Array())).toBeNull();
  });

  // 잡는 결함: SPS의 프로파일·레벨을 못 읽어 디코더가 맞지 않는 코덱으로 설정된다(화면이 안 나온다). 시작 코드는 3바이트·4바이트 둘 다 온다.
  it('derives the WebCodecs codec string from the SPS in either start-code form', () => {
    expect(avcCodecString(new Uint8Array([0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, 0xac]))).toBe('avc1.640028');
    expect(avcCodecString(new Uint8Array([0, 0, 1, 0x67, 0x42, 0xc0, 0x1f, 0x01]))).toBe('avc1.42c01f');
    expect(avcCodecString(new Uint8Array([0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80]))).toBeNull();
  });
});

describe('device choice', () => {
  const ios = { id: 'U1', name: 'iPhone 18 Pro', state: 'booted' as const };
  const droid = { id: 'emulator-5554', name: 'Pixel_8', state: 'booted' as const };

  // 잡는 결함: 꺼진 기기를 붙이려 하거나, Android가 iOS보다 먼저 붙는다(규칙: 켜진 첫 기기, iOS 먼저).
  it('picks the first booted device, iOS first, and nothing when none is on', () => {
    const l = list({
      ios: { available: true, reason: null, devices: [{ id: 'U0', name: 'iPhone 17', state: 'shutdown' }, ios] },
      android: { available: true, reason: null, devices: [droid] },
    });
    expect(pickDefaultDevice(l)).toEqual({ platform: 'ios', id: 'U1', name: 'iPhone 18 Pro', physical: false });
    expect(pickDefaultDevice(list())).toBeNull();
  });

  // 잡는 결함: 에뮬레이터를 다시 켜 시리얼(emulator-5554 → 5556)이 바뀌었을 때 저장해 둔 기기를 못 찾아 '기기 없음'이 된다.
  it('finds a saved Android device again by name after its serial changes', () => {
    const l = list({ android: { available: true, reason: null, devices: [{ id: 'emulator-5556', name: 'Pixel_8', state: 'booted' }] } });
    const found = resolveDevice(l, { platform: 'android', id: 'emulator-5554', name: 'Pixel_8' });
    expect(found?.ref).toEqual({ platform: 'android', id: 'emulator-5556', name: 'Pixel_8', physical: false });
    expect(resolveDevice(l, { platform: 'ios', id: 'U9' })).toBeNull();
  });

  // 잡는 결함: 저장해 둔 시리얼(emulator-5554)이 지금은 다른 AVD의 것인데 이름보다 먼저 믿어 엉뚱한 에뮬레이터에 붙고 메뉴 체크도 그쪽에 붙는다.
  it('does not trust a saved emulator serial that now belongs to another AVD, but trusts a physical device serial', () => {
    const l = list({
      android: {
        available: true,
        reason: null,
        devices: [
          { id: 'emulator-5554', name: 'Pixel_9', state: 'booted' },
          { id: 'R58M', name: 'SM_G', state: 'booted', physical: true },
        ],
      },
    });
    expect(resolveDevice(l, { platform: 'android', id: 'emulator-5554', name: 'Pixel_8' })).toBeNull();
    expect(resolveDevice(l, { platform: 'android', id: 'R58M', name: 'SM_G' })?.ref.id).toBe('R58M');
    const items = deviceMenuItems(l, { platform: 'android', id: 'emulator-5554', name: 'Pixel_8' }, t);
    expect(items.filter((i) => 'checked' in i && i.checked)).toEqual([]);
  });

  // 잡는 결함: 실기기와 AVD의 이름이 같을 때 참조의 physical 구분을 무시하고 엉뚱한 쪽에 붙는다.
  it('keeps physical and emulator apart even when they share a name', () => {
    const l = list({
      android: {
        available: true,
        reason: null,
        devices: [
          { id: 'emulator-5554', name: 'Pixel_8', state: 'booted' },
          { id: 'Pixel_8', name: 'Pixel_8', state: 'booted', physical: true },
        ],
      },
    });
    expect(resolveDevice(l, { platform: 'android', id: 'Pixel_8', name: 'Pixel_8', physical: true })?.info.physical).toBe(true);
    expect(resolveDevice(l, { platform: 'android', id: 'Pixel_8', name: 'Pixel_8', physical: false })?.info.physical).not.toBe(true);
  });

  // 잡는 결함: 못 쓰는 플랫폼(Xcode·SDK 없음)이 메뉴에서 고를 수 있는 항목으로 뜨거나 사유 없이 비어 보인다. 지금 기기에 체크가 안 붙는다.
  it('builds the device menu: unavailable platform shows its reason, current device is checked', () => {
    const l = list({
      ios: { available: true, reason: null, devices: [ios, { id: 'U2', name: 'iPad', state: 'shutdown' }] },
      android: { available: false, reason: 'sdk-missing', devices: [] },
    });
    const items = deviceMenuItems(l, { platform: 'ios', id: 'U1', name: 'iPhone 18 Pro' }, t);
    expect(items).toEqual([
      { header: 'mobile.menu.ios' },
      { id: 'ios|U1', label: 'iPhone 18 Pro', keybinding: 'mobile.menu.state.booted', checked: true },
      { id: 'ios|U2', label: 'iPad', keybinding: 'mobile.menu.state.shutdown', checked: false },
      { separator: true },
      { header: 'mobile.menu.android' },
      { id: 'unavailable|android', label: 'mobile.reason.sdk-missing', disabled: true },
    ]);
    expect(parseMenuId('ios|U1')).toEqual({ platform: 'ios', id: 'U1' });
    expect(parseMenuId('unavailable|android')).toBeNull();
  });
});

describe('restoreMobileData', () => {
  // 잡는 결함: 저장 파일이 깨졌을 때 모르는 플랫폼·id 없는 기기를 그대로 살려 스트림 시작이 실패한다(탭은 살리고 기기만 버려야 한다).
  it('keeps the path and drops a malformed saved device', () => {
    expect(restoreMobileData({ path: '/ws', device: { platform: 'android', id: 'e1', name: 'Pixel' } })).toEqual({
      path: '/ws',
      device: { platform: 'android', id: 'e1', name: 'Pixel' },
    });
    expect(restoreMobileData({ path: '/ws', device: { platform: 'windows', id: 'x' } })).toEqual({ path: '/ws' });
    expect(restoreMobileData({ device: {} })).toBeNull();
  });
});
