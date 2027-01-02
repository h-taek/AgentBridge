import { hostOs } from '@ergane/ui/platform';

export const SF_MONO = 'SF Mono';
export const DEFAULT_MONO = hostOs === 'windows' ? 'Cascadia Mono' : SF_MONO;
export const WINDOWS_TEXT_FONT = '"Segoe UI", "Malgun Gothic", sans-serif';
