// @ergane-plugin — Ergane가 설치한다. 고치면 다음 세션을 띄울 때 되돌아간다.
// opencode 화면마다 돈다. Ergane가 띄운 화면(환경에 ERGANE_WS_SESSION이 있다)에서만 일한다.
import { spawn } from "node:child_process"
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { join } from "node:path"

const TABS = __TABS__
const CLI = __CLI__
const POLL_MS = 20

export default {
  id: "ergane.tui",
  setup(ctx) {
    const session = process.env.ERGANE_WS_SESSION
    const workspace = process.env.ERGANE_WS_DIR
    if (!session || !workspace) return
    const instructions = join(workspace, "sessions", session, "ergane-instructions.md")
    const linked = new Set()
    const running = new Set()
    let last

    const current = () => ctx.ui.router.current()?.sessionID
    // 서버 플러그인이 이 대화에 붙일 지시문을 찾는 자리다. 첫 요청보다 먼저 있어야 해서 core를 거치지 않는다.
    const link = () => {
      const id = current()
      if (!id || id === last || !/^[\w-]+$/.test(id)) return
      try {
        mkdirSync(TABS, { recursive: true })
        writeFileSync(join(TABS, id), instructions)
        linked.add(id)
        last = id
      } catch {}
    }

    // 하나가 끝난 뒤 다음을 보낸다. 짧은 턴에서 종료 신호가 시작 신호를 앞지르지 않게 한다.
    let queue = Promise.resolve()
    const send = (event, data) => {
      queue = queue.then(
        () =>
          new Promise((done) => {
            const child = spawn(CLI, ["hook", "--agent", "opencode", "--event", event], {
              stdio: ["pipe", "ignore", "ignore"],
            })
            child.on("error", done)
            child.on("close", done)
            child.stdin.on("error", () => {})
            child.stdin.end(JSON.stringify({ session_id: data.sessionID, error: data.error }))
          }),
      )
    }

    link()
    const timer = setInterval(link, POLL_MS)
    const off = [
      ctx.data.on("session.execution.started", (event) => {
        link()
        const id = event.data?.sessionID
        if (!id || id !== current()) return
        running.add(id)
        send("session.execution.started", event.data)
      }),
      ...["succeeded", "failed", "interrupted"].map((kind) =>
        ctx.data.on(`session.execution.${kind}`, (event) => {
          // 화면이 다른 대화로 옮겨 갔어도 알린다. 버릴지는 core가 정한다.
          if (running.delete(event.data?.sessionID)) send(`session.execution.${kind}`, event.data)
        }),
      ),
    ]
    return () => {
      clearInterval(timer)
      for (const stop of off) stop?.()
      for (const id of linked) {
        const file = join(TABS, id)
        try {
          // 다른 탭이 같은 대화를 열어 바꿔 쓴 것은 두고 간다.
          if (readFileSync(file, "utf8") === instructions) rmSync(file)
        } catch {}
      }
    }
  },
}
