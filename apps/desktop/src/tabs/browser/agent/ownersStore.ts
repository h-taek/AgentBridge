// 탭 주인 기록(owners.ts)을 앱 저장소 `browser-tab-owners`에 둔다. 탭 번호도 함께 남겨, 앱을 다시 연 뒤 옛 번호가 다른 탭을 가리키지
// 않게 한다.
import { readStore, writeStore } from '../../../app_store/api';
import { findTab } from '../../../state/actions';
import { restored, state } from '../../../state/store';
import { onOwnersChange, restoreOwners, snapshotOwners, type OwnersFile } from './owners';

const STORE = 'browser-tab-owners';
let loaded: Promise<void> | undefined;
let saving: Promise<void> = Promise.resolve();

/** 저장된 기록을 한 번 읽는다. 첫 명령은 이것을 기다린다. 읽지 못하면 빈 기록에서 시작한다. */
export function loadOwners(): Promise<void> {
  loaded ??= readStore<OwnersFile>(STORE)
    .then(restoreOwners)
    .catch(() => undefined)
    .then(() =>
      onOwnersChange(() => {
        // 창을 되살리기 전에는 탭이 아직 없으므로 닫힌 탭으로 보지 않는다.
        saving = saving.then(() => writeStore(STORE, snapshotOwners((id) => !restored() || findTab(state, id) !== null)).catch(() => undefined));
      }),
    );
  return loaded;
}
