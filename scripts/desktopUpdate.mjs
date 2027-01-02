// 데스크톱 자동 업데이트 발행물의 이름과 `latest.json`(spec/03 14절). package-desktop.mjs가 쓴다.
// `latest.json`은 Tauri 업데이터의 정적 형식이다: 버전 · 발행 시각 · 플랫폼별 묶음 주소와 서명(.sig 파일 내용).

const RELEASES = 'https://github.com/h-taek/Ergane/releases/download';

/** 저장소 루트에 놓는 발행물 이름. `ext`는 dmg · app.tar.gz · app.tar.gz.sig. */
export const assetName = (version, ext) => `ergane-desktop-darwin-arm64-${version}.${ext}`;

/** `desktop-latest` 릴리스에 올리는 `latest.json`. 묶음은 그 버전의 `desktop-v<버전>` 릴리스에 있다. */
export const windowsAssetName = (version) => `ergane-desktop-windows-x64-${version}-setup.exe`;

export function latestJson({ version, signature, windowsSignature, pubDate }) {
  if (!signature || !windowsSignature) throw new Error('두 운영체제의 서명이 모두 필요하다');
  return {
    version,
    pub_date: pubDate,
    platforms: {
      'darwin-aarch64': {
        signature,
        url: `${RELEASES}/desktop-v${version}/${assetName(version, 'app.tar.gz')}`,
      },
      'windows-x86_64': {
        signature: windowsSignature,
        url: `${RELEASES}/desktop-v${version}/${windowsAssetName(version)}`,
      },
    },
  };
}
