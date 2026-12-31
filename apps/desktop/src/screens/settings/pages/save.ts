// 앱 설정을 저장하고, 실패하면 토스트로 알린다(일반 · 모양 페이지).
import { t } from '../../../i18n';
import { toast } from '../../../overlays';
import { messageOf, updateApp } from '../data';

export async function save(mutate: Parameters<typeof updateApp>[0]): Promise<void> {
  try {
    await updateApp(mutate);
  } catch (e) {
    void toast({ kind: 'error', message: t('settings.save.failed', { error: messageOf(e) }) });
  }
}
