// 업데이트 안내(spec/02 2.10절, 목업 11 '업데이트 안내'). core에 붙을 때마다 묻고, core가 이 앱에 아직 안 보인 안내 문서를 주면
// 창 가운데 팝업으로 한 번 그린다. 판정과 본 기록은 core가 한다(whatsNew.take). 닫기는 X와 Esc.
// 공통 틀(OverlayHost)은 건드리지 않고 검색 창처럼 body에 스스로 붙으며, 떠 있는 동안 holdOverlay로 웹뷰를 가린다.
import { LOCAL } from '../../core/ref'
import { Show, createSignal, onCleanup, onMount } from 'solid-js'
import { render } from 'solid-js/web'
import { readAppSettings } from '../../app_store/api'
import { onReady, request } from '../../core/client'
import { pickLanguage, t } from '../../i18n'
import { fsRead } from '../../panels/files/api'
import { MdPreview } from '../../tabs/editor/mdPreview'
import { Icon } from '../../ui/icons'
import { holdOverlay } from '..'
import './whatsNew.css'

const [doc, setDoc] = createSignal<{ path: string; source: string } | null>(null)
let host: HTMLElement | null = null

async function check(): Promise<void> {
  // 표시 언어는 앱 설정을 읽은 뒤의 값으로 고른다(붙는 순간에는 아직 시스템 언어일 수 있다).
  const settings = await readAppSettings().catch(() => null)
  const locale = pickLanguage(settings?.language, globalThis.navigator?.language)
  const r = await request('whatsNew.take', { locale })
  if (!r.path) return
  const read = await fsRead(r.path)
  if (read.content === null || read.content.trim() === '') return
  if (!host) {
    host = document.createElement('div')
    document.body.appendChild(host)
    render(() => <WhatsNew />, host)
  }
  setDoc({ path: r.path, source: read.content })
}

/** 붙을 때마다 안내를 묻는다. 셸이 한 번 부르고, 돌려받은 함수로 그만둔다. */
export function startWhatsNew(): () => void {
  return onReady((r) => (r.device ?? LOCAL) === LOCAL && void check().catch(() => undefined))
}

function WhatsNew() {
  return (
    <Show when={doc()} keyed>
      {(d) => <Sheet path={d.path} source={d.source} />}
    </Show>
  )
}

function Sheet(props: { path: string; source: string }) {
  const release = holdOverlay()
  const close = () => setDoc(null)
  const onKey = (e: KeyboardEvent) => {
    if (e.key !== 'Escape') return
    e.preventDefault()
    e.stopPropagation()
    close()
  }
  onMount(() => window.addEventListener('keydown', onKey, true))
  onCleanup(() => {
    window.removeEventListener('keydown', onKey, true)
    release()
  })
  return (
    <>
      <div class="scr" data-probe="overlay.whats-new.scrim" />
      <div class="ov wn" role="dialog" aria-modal="true" data-probe="overlay.whats-new">
        <button type="button" class="x" title={t('shell.whatsNew.close')} onClick={close}>
          <Icon name="x" />
        </button>
        <MdPreview source={[props.source]} path={props.path} onScroll={() => undefined} />
      </div>
    </>
  )
}
