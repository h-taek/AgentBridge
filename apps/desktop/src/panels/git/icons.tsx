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
