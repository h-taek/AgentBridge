// 이 기기의 파일을 원격 기기로 올린다. 바이트는 백엔드가 바로 옮긴다(src-tauri/src/remote/copy.rs).
import { call } from '../invoke';
import { refOf, splitRef, type Device } from './ref';

/** 그 기기의 임시 폴더로 올린다. 놓인 경로(기기를 붙인 것)를 돌려준다. */
export async function uploadTemp(device: Device, source: string): Promise<string> {
  const [path] = await call<string[]>('remote_copy', { host: device, sources: [source] });
  return refOf(device, path);
}

/** 원격 폴더 `dir`로 올려 복사한다. 거절의 모양은 fsCopy와 같다. */
export async function uploadInto(sources: string[], dir: string, replace: boolean): Promise<void> {
  const { device, path } = splitRef(dir);
  await call('remote_copy', { host: device, sources, dir: path, replace });
}
