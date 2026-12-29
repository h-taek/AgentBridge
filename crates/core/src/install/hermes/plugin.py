# @ergane-plugin — Ergane가 설치한다. 고치면 다음 세션을 띄울 때 되돌아간다.
"""Hermes gateway에서 Ergane 탭의 대화를 Ergane에 잇는다.

- 턴 시작과 끝을 `ergane hook`으로 알린다.
- 모델을 부르기 직전에 그 탭의 지시문을 시스템 프롬프트 끝에 붙인다.
- Ergane가 만든 요약용 대화는 시스템 프롬프트를 한 줄로 바꾸고 도구를 뺀다.
- Ergane 탭이 쓴 gateway는 더 쓰는 곳이 없으면 끈다.

클래식 화면도 플러그인을 읽는다. 거기서는 화면이 지금 보는 대화를 파일에 적는 일만 한다.
"""
import json
import os
import re
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

TABS = Path(__TABS__)
ROOTS = [Path(p) for p in __ROOTS__]
CLI = __CLI__
REFINE_PREFIX = __REFINE_PREFIX__
REFINE_SYSTEM = __REFINE_SYSTEM__

POLL_SECONDS = 0.05
HOOK_LIMIT = 15
# 마지막으로 쓴 뒤 gateway를 끄기까지.
IDLE_SECONDS = 30
IDLE_POLL_SECONDS = 2
SAFE_ID = re.compile(r"[\w-]+")

_lock = threading.Lock()
_pending = {}
_started = {}
_inner = set()
# 이 gateway를 Ergane가 켰거나 Ergane 탭이 썼는가.
_ours = threading.Event()


def _bound_env():
    """이 대화를 만든 쪽이 준 환경. Hermes 내부 모듈이라 없으면 비어 있는 것으로 본다."""
    try:
        from agent.session_client_env import tool_env

        return dict(tool_env() or {})
    except Exception:
        return {}


def _viewers(conversation):
    """지금 이 대화를 보는 Ergane 세션들. 최근에 옮겨 온 것이 앞이다."""
    found = []
    try:
        links = list(TABS.iterdir())
    except OSError:
        return []
    for link in links:
        try:
            if json.loads(link.read_text("utf-8")).get("session_id") == conversation:
                found.append((link.stat().st_mtime, link.name))
        except (OSError, ValueError, AttributeError):
            continue
    return [name for _, name in sorted(found, reverse=True)]


def _tab(conversation, inner=False):
    """이 대화의 신호와 지시문이 갈 Ergane 세션."""
    if not conversation:
        return None
    viewers = _viewers(conversation)
    maker = _bound_env().get("ERGANE_WS_SESSION")
    if maker or viewers:
        _ours.set()
    if maker in viewers:
        return maker
    if viewers:
        return viewers[0]
    return None if inner else maker


def _workspace(session):
    """그 세션의 폴더가 있는 워크스페이스. 프로젝트 폴더를 옮기면 만들 때의 값과 달라진다."""
    if not session or not SAFE_ID.fullmatch(session):
        return None
    known = _bound_env().get("ERGANE_WS_DIR")
    if known and (Path(known) / "sessions" / session).is_dir():
        return Path(known)
    for root in ROOTS:
        for folder in root.glob("*/sessions/" + session):
            return folder.parent.parent
    return None


def _run_hook(session, workspace, event, data):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("ERGANE_", "HERMES_SESSION"))}
    env.update(ERGANE_WS_DIR=str(workspace), ERGANE_WS_SESSION=session)
    try:
        subprocess.run(
            [CLI, "hook", "--agent", "hermes", "--event", event],
            input=json.dumps(data, ensure_ascii=False).encode("utf-8", "replace"),
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            env=env,
            timeout=HOOK_LIMIT,
        )
    except (OSError, subprocess.SubprocessError):
        pass


def _drain(conversation):
    while True:
        with _lock:
            waiting = _pending[conversation]
            if not waiting:
                del _pending[conversation]
                return
            job = waiting.pop(0)
        _run_hook(*job)


def _send(conversation, session, event, data):
    """대화마다 앞 신호를 다 보낸 뒤 다음을 보낸다. 모델 호출은 기다리지 않는다."""
    workspace = _workspace(session)
    if workspace is None:
        return
    job = (session, workspace, event, {"session_id": conversation, **data})
    with _lock:
        if conversation in _pending:
            _pending[conversation].append(job)
            return
        _pending[conversation] = [job]
    threading.Thread(target=_drain, args=(conversation,), daemon=True).start()


def _on_start(session_id=None, parent_session_id=None, **_):
    if parent_session_id:
        _inner.add(session_id)
    tab = _tab(session_id, inner=bool(parent_session_id))
    if tab and not tab.startswith(REFINE_PREFIX):
        _started[session_id] = tab
        _send(session_id, tab, "pre_llm_call", {})


def _on_end(session_id=None, interrupted=None, **_):
    # 화면이 다른 대화로 옮겨 갔어도 시작을 알린 탭에 알린다. 버릴지는 core가 정한다.
    tab = _started.pop(session_id, None)
    if tab:
        _send(session_id, tab, "on_session_end", {"interrupted": bool(interrupted)})


def _with_system(request, api_mode, text, replace):
    """시스템 프롬프트 끝에 `text`를 붙인(`replace`면 바꾼) 요청. 모르는 모양이면 `None`이다."""

    def joined(old):
        if replace or not old:
            return text
        if isinstance(old, str):
            return old + "\n\n" + text
        if isinstance(old, list):
            return [*old, {"type": "text", "text": text}]
        return None

    key = {"anthropic_messages": "system", "codex_responses": "instructions"}.get(str(api_mode))
    if key:
        new = joined(request.get(key))
        return None if new is None else {**request, key: new}
    messages = request.get("messages")
    if str(api_mode) != "chat_completions" or not isinstance(messages, list) or not messages:
        return None
    first = messages[0]
    if not isinstance(first, dict) or first.get("role") not in ("system", "developer"):
        return {**request, "messages": [{"role": "system", "content": text}, *messages]}
    content = joined(first.get("content"))
    if content is None:
        return None
    return {**request, "messages": [{**first, "content": content}, *messages[1:]]}


def _on_request(request=None, session_id=None, api_mode=None, **_):
    if not isinstance(request, dict):
        return None
    tab = _tab(session_id, inner=session_id in _inner)
    if not tab:
        return None
    if tab.startswith(REFINE_PREFIX):
        bare = {k: v for k, v in request.items() if k not in ("tools", "tool_choice", "parallel_tool_calls")}
        changed = _with_system(bare, api_mode, REFINE_SYSTEM, replace=True)
        return {"request": changed} if changed else None
    workspace = _workspace(tab)
    if workspace is None:
        return None
    try:
        text = (workspace / "sessions" / tab / "ergane-instructions.md").read_text("utf-8")
    except OSError:
        return None
    changed = _with_system(request, api_mode, text, replace=False)
    if changed is None:
        why = "Hermes 요청 모양이 달라 지시문을 붙이지 못했다: " + str(api_mode)
        _send(session_id, tab, "plugin-error", {"error": why})
        return None
    return {"request": changed}


def _quiet(work):
    """이 플러그인의 오류로 Hermes의 턴이 멈추지 않게 한다."""

    def run(**given):
        try:
            return work(**given)
        except Exception:
            return None

    return run


def _write_link(session, conversation):
    TABS.mkdir(parents=True, exist_ok=True)
    draft = TABS / f".{session}.{os.getpid()}"
    draft.write_text(json.dumps({"session_id": conversation}), "utf-8")
    os.replace(draft, TABS / session)


def _watch_screen(session):
    last = None
    while True:
        now = os.environ.get("HERMES_SESSION_ID")
        if now and now != last:
            try:
                _write_link(session, now)
                last = now
            except OSError:
                pass
        time.sleep(POLL_SECONDS)


def _is_idle():
    """Hermes가 `--idle-exit` gateway를 스스로 끌 때 보는 조건 그대로다. 기다리는 시간만 짧다."""
    from gateway.run import _gateway_runner_ref
    from gateway.run_idle_exit import busy_reason

    runner = _gateway_runner_ref()
    return runner is not None and busy_reason(runner, window=IDLE_SECONDS) is None


def _watch_idle():
    """붙은 화면, 도는 일, 메신저, 예약 작업이 없으면 끈다. 판정하지 못하면 두고 Hermes가 끄기를 기다린다."""
    idle = 0
    while True:
        time.sleep(IDLE_POLL_SECONDS)
        try:
            idle = idle + 1 if _ours.is_set() and _is_idle() else 0
        except Exception:
            return
        if idle == 2:
            # SIGTERM은 밖에서 죽인 것으로 기록된다. SIGINT가 사용자가 멈춘 것과 같은 길이다.
            os.kill(os.getpid(), signal.SIGINT)
            return


def register(ctx):
    if "gateway" not in sys.argv[1:]:
        session = os.environ.get("ERGANE_WS_SESSION")
        if session and SAFE_ID.fullmatch(session):
            threading.Thread(target=_watch_screen, args=(session,), daemon=True).start()
        return
    ctx.register_hook("pre_llm_call", _quiet(_on_start))
    ctx.register_hook("on_session_end", _quiet(_on_end))
    ctx.register_middleware("llm_request", _quiet(_on_request))
    if os.environ.get("ERGANE_GATEWAY"):
        _ours.set()
    # 다시 읽히면 앞에 띄운 것이 계속 본다.
    running = any(t.name == "ergane-idle" for t in threading.enumerate())
    if "--idle-exit" in sys.argv and not running:
        threading.Thread(target=_watch_idle, name="ergane-idle", daemon=True).start()
