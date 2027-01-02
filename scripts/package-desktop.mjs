// 빌드하는 운영체제에 맞는 데스크톱 묶기.
import { windows } from './platform/win.mjs';
await import(windows ? './desktop/win.mjs' : './desktop/mac.mjs');
