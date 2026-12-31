// Monaco 묶음을 처음 쓸 때 한 번 불러온다. 앱을 켤 때는 읽지 않는다.
import type * as Setup from './setup';

let loading: Promise<typeof Setup> | undefined;

export const loadMonaco = (): Promise<typeof Setup> =>
  (loading ??= import('./setup').catch((e: unknown) => {
    loading = undefined;
    throw e;
  }));
