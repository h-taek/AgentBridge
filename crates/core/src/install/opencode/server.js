// @ergane-plugin — Ergane가 설치한다. 고치면 다음 세션을 띄울 때 되돌아간다.
// opencode 공유 서버에서 돈다. Ergane 탭에 연결된 대화와 Ergane가 만든 요약용 대화에만 일한다.
import { existsSync, readFileSync } from "node:fs"
import { join } from "node:path"

const TABS = __TABS__
const RUN = __RUN__
const UNSAFE = new RegExp(__UNSAFE__)
const REFINE_PREFIX = __REFINE_PREFIX__
const REFINE_SYSTEM = __REFINE_SYSTEM__

const tab = (id) => (/^[\w-]+$/.test(id ?? "") ? join(TABS, id) : undefined)

const ours = (command) =>
  (command === RUN || command.startsWith(RUN + " ")) && !UNSAFE.test(command)

export default {
  id: "ergane",
  async setup(ctx) {
    await ctx.session.hook("context", (event) => {
      if (event.sessionID?.startsWith(REFINE_PREFIX)) {
        event.system.splice(0, event.system.length, { type: "text", text: REFINE_SYSTEM })
        for (const name of Object.keys(event.tools ?? {})) delete event.tools[name]
        return
      }
      const link = tab(event.sessionID)
      if (!link) return
      let text
      try {
        text = readFileSync(readFileSync(link, "utf8").trim(), "utf8")
      } catch {
        return
      }
      event.system.push({ type: "text", text })
    })
    await ctx.permission.hook("evaluate", (event) => {
      if (event.action !== "shell" || event.effect !== "ask") return
      const link = tab(event.sessionID)
      if (!link || !existsSync(link)) return
      if (event.resources.length && event.resources.every(ours)) event.effect = "allow"
    })
  },
}
