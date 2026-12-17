// GitHub 쪽 작은 선 아이콘. 공통 아이콘 모음(ui/icons)에 없는 것만 여기 둔다(목업 06의 symbol).
export function PrIcon(props: { size?: number; class?: string }) {
  const size = () => props.size ?? 14;
  return (
    <svg class={`i ${props.class ?? ''}`} width={size()} height={size()} viewBox="0 0 24 24" aria-hidden="true">
      <circle cx="6" cy="6" r="2.2" />
      <circle cx="6" cy="18" r="2.2" />
      <circle cx="18" cy="18" r="2.2" />
      <path d="M6 8.2v7.6M18 15.8V10a3 3 0 0 0-3-3h-4" />
      <path d="M13 4.5 10.5 7 13 9.5" />
    </svg>
  );
}

export function IssueIcon(props: { size?: number; class?: string }) {
  const size = () => props.size ?? 14;
  return (
    <svg class={`i ${props.class ?? ''}`} width={size()} height={size()} viewBox="0 0 24 24" aria-hidden="true">
      <circle cx="12" cy="12" r="8.5" />
      <circle cx="12" cy="12" r="1.6" fill="currentColor" />
    </svg>
  );
}

export function PlayIcon() {
  return (
    <svg class="i" width="14" height="14" viewBox="0 0 24 24" aria-hidden="true">
      <path d="M8 5.5v13l10-6.5z" />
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
