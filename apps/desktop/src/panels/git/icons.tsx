// 패널 안 작은 선 아이콘. 공통 아이콘 모음(ui/icons)에 없는 것만 여기 둔다(목업 05의 symbol).
import { Icon } from '../../ui/icons';

export function PlusIcon() {
  return <Icon name="plus" size={14} />;
}
export function MinusIcon() {
  return (
    <svg class="i" width="14" height="14" viewBox="0 0 24 24" aria-hidden="true">
      <path d="M5 12h14" />
    </svg>
  );
}
/** 푸시(위 화살표와 받침). */
export function PushIcon() {
  return (
    <svg class="i" width="14" height="14" viewBox="0 0 24 24" aria-hidden="true">
      <path d="M12 16V5M7 10l5-5 5 5M5 20h14" />
    </svg>
  );
}
export function BranchIcon() {
  return (
    <svg class="i" width="14" height="14" viewBox="0 0 24 24" aria-hidden="true">
      <circle cx="6" cy="6" r="2" />
      <circle cx="6" cy="18" r="2" />
      <circle cx="18" cy="8" r="2" />
      <path d="M6 8v8M18 10c0 4-4 4-10 6" />
    </svg>
  );
}

/** 그래프 참조 배지: 지금 브랜치(과녁)·다른 지역 브랜치(가지)·원격 브랜치(구름). VS Code 그래프와 같은 모양이다. */
export function RefIcon(props: { kind: 'head' | 'upstream' | 'local' | 'remote' }) {
  return (
    <svg class="i" width="12" height="12" viewBox="0 0 24 24" aria-hidden="true">
      {props.kind === 'head' ? (
        <>
          <circle cx="12" cy="12" r="8" />
          <circle cx="12" cy="12" r="3.5" />
        </>
      ) : props.kind === 'local' ? (
        <>
          <circle cx="6" cy="6" r="2" />
          <circle cx="6" cy="18" r="2" />
          <circle cx="18" cy="8" r="2" />
          <path d="M6 8v8M18 10c0 4-4 4-10 6" />
        </>
      ) : (
        <path d="M7.5 18.5h9.5a4 4 0 0 0 .6-7.95A5.5 5.5 0 0 0 7 9.6a4.5 4.5 0 0 0 .5 8.9z" />
      )}
    </svg>
  );
}
