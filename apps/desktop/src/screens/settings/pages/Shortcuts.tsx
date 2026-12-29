// 키보드 단축키 페이지(목업 09 #p-keys): 명령 등록부를 읽기 전용으로 보인다. 고치기는 없다(명세 6.8절).
import { For, type JSX } from 'solid-js';
import { allCommands, formatKeybinding, type Command } from '../../../commands/registry';
import { t } from '../../../i18n';
import { Row, Section } from '../parts';

/** 명세 6.8절의 묶음: 앱 · 탭. 목록에 없는 명령은 앱 묶음에 든다. */
const TAB_COMMANDS = new Set(['shell.newTerminal', 'shell.closeTab', 'shell.closeWorkspace', 'shell.nextWorkspace', 'shell.prevWorkspace', 'shell.splitRight', 'shell.sideBySide']);

function Keys(props: { binding: string }): JSX.Element {
  return <kbd class="keys">{formatKeybinding(props.binding)}</kbd>;
}

export function Shortcuts() {
  const bound = () => allCommands().filter((c): c is Command & { keybinding: string } => !!c.keybinding);
  const group = (tab: boolean) => bound().filter((c) => TAB_COMMANDS.has(c.id) === tab);
  const line = (c: Command & { keybinding: string }) => (
    <Row id={c.id} name={t(c.titleKey)}>
      <Keys binding={c.keybinding} />
    </Row>
  );
  return (
    <>
      <Section title={t('settings.section.shortcutsApp')}>
        <For each={group(false)}>{line}</For>
      </Section>
      <Section title={t('settings.section.shortcutsTab')}>
        <For each={group(true)}>{line}</For>
      </Section>
    </>
  );
}
