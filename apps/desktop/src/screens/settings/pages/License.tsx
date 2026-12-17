// 라이선스 페이지(목업 09 #p-lic): AgentBridge 라이선스(저장소 LICENSE)와 오픈소스 고지(리소스 NOTICE).
// 두 본문은 빌드 때 읽는다. 파일이 없으면 펼칠 때 안내가 보인다. NOTICE는 build-notice.mjs --desktop이 만든다.
import { t } from '../../../i18n';
import { Row, Expand, Section } from '../parts';

// 와일드카드로 쓴다: 정확한 파일 경로는 파일이 없을 때 빌드가 깨진다(Vite가 디렉터리를 훑지 못한다). 없으면 빈 결과다.
const license = import.meta.glob('../../../../../../LICEN[CS]E*', { query: '?raw', import: 'default', eager: true }) as Record<string, string>;
const notice = import.meta.glob('../../../../src-tauri/resources/NOTICE*', { query: '?raw', import: 'default', eager: true }) as Record<string, string>;

export function License() {
  return (
    <>
      <Section title={t('settings.section.agentbridge')}>
        <Row id="agentbridgeLicense" name={t('settings.row.agentbridgeLicense')} desc={t('settings.row.agentbridgeLicense.desc')}>
          <Expand id="license" body={Object.values(license)[0]} missing="settings.license.missing" />
        </Row>
      </Section>
      <Section title={t('settings.section.oss')}>
        <Row id="notice" name={t('settings.row.notice')} desc={t('settings.row.notice.desc')}>
          <Expand id="notice" body={Object.values(notice)[0]} missing="settings.notice.missing" />
        </Row>
      </Section>
    </>
  );
}
