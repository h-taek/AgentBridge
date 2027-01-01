// macOS에서 웹의 wheel 이벤트로 마우스 휠과 트랙패드를 가를 수 없어 백엔드가 알려 준다.
import { listen } from '@tauri-apps/api/event';
import { hostOs } from '@ergane/ui/platform';

type Device = 'trackpad' | 'wheel' | 'smooth-wheel';

let device: Device = 'trackpad';

/** 공통 틀이 한 번 부른다. 화면이 닫혀 있는 동안 바뀐 것도 알아야 한다. */
export function startWheelDevice(): () => void {
  if (hostOs === 'windows') return () => undefined;
  const off = listen<Device>('wheel:device', (e) => void (device = e.payload));
  return () => void off.then((f) => f()).catch(() => undefined);
}

/** 마우스 휠이 세로로 구른 만큼의 배율. 마우스 휠이 아니면 null. */
export function wheelZoom(deltaY: number, ctrlKey: boolean): number | null {
  if (hostOs === 'windows') return Math.exp(-deltaY * 0.0022);
  if (ctrlKey || device === 'trackpad' || deltaY === 0) return null;
  // 한 칸씩 도는 바퀴는 천천히 굴리면 4px, 빨리 굴리면 수백 px로 온다. 한 칸이 9~42%가 되게 한다.
  const px = device === 'wheel' ? Math.sign(deltaY) * Math.min(160, Math.max(40, Math.abs(deltaY))) : deltaY;
  return Math.exp(-px * 0.0022);
}
