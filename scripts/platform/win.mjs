// 빌드와 묶기에 쓰는 호스트별 값.
export const windows = process.platform === 'win32';
export const rustTarget = windows ? 'x86_64-pc-windows-msvc' : 'aarch64-apple-darwin';
export const extensionTarget = windows ? 'win32-x64' : 'darwin-arm64';
