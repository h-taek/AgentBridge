// 브라우저 탭 일반 웹 페이지의 사이트별 배율(spec/02 6.3절). 사이트는 주소의 호스트(포트 포함)이고, 값은 퍼센트(뷰어 배율 단계,
// @agentbridge/ui/viewerNav zoomStep)다. 100%는 적지 않는다. 앱 저장소 `site-zoom`에 둬 앱을 다시 열어도 남는다.
// 같은 사이트를 연 탭(WebPage)은 모두 이 값을 따른다.
import { zoomStep } from '@agentbridge/ui/viewerNav';
import { createStore, produce, reconcile } from 'solid-js/store';
import { readStore, writeStore } from '../../app_store/api';

const STORE = 'site-zoom';
/** 뷰어 서버는 열 때마다 포트가 달라도 하나의 사이트로 배율을 공유한다. */
export const VIEWER_SITE = '127.0.0.1';
const [sites, setSites] = createStore<Record<string, number>>({});
let loaded: Promise<void> | null = null;

/** 저장된 배율을 한 번 읽어 온다. 읽지 못하면 모두 100%다. */
export function loadSiteZoom(): Promise<void> {
  loaded ??= readStore<{ sites?: Record<string, number> }>(STORE)
    .then((file) => {
      const valid = Object.entries(file?.sites ?? {}).filter(([, v]) => Number.isFinite(v) && v >= 25 && v <= 200 && v !== 100);
      setSites(reconcile(Object.fromEntries(valid)));
    })
    .catch(() => undefined);
  return loaded;
}

/** 주소의 사이트. http·https가 아니면 null(배율을 기억하지 않는다). */
export function siteOf(url: string | null | undefined): string | null {
  if (!url) return null;
  try {
    const u = new URL(url);
    return u.protocol === 'http:' || u.protocol === 'https:' ? u.host : null;
  } catch {
    return null;
  }
}

/** 그 사이트의 배율(퍼센트). Solid 안에서 부르면 바뀔 때 다시 계산된다. */
export function zoomOf(site: string | null): number {
  return (site && sites[site]) || 100;
}

function save(): void {
  void writeStore(STORE, { sites: { ...sites } }).catch(() => undefined);
}

/** 확대(1) · 축소(-1) · 100%로(0). */
export async function stepSiteZoom(site: string, dir: -1 | 0 | 1): Promise<void> {
  await loadSiteZoom();
  const next = dir === 0 ? 100 : zoomStep(zoomOf(site), dir);
  if (next === zoomOf(site)) return;
  setSites(
    produce((s) => {
      if (next === 100) delete s[site];
      else s[site] = next;
    }),
  );
  save();
}
