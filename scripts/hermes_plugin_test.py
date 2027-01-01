"""Hermes 플러그인의 동작 시험. 채울 자리는 설치 때 core가 채우는 값의 모양으로 채운다.

인자는 `ergane` 대신 불릴 가짜 프로그램과 그것이 적는 파일이다(hermes-plugin.test.mjs).
"""
import json
import os
import sys
import tempfile
import threading
import time
import types
import unittest
from unittest import mock
from pathlib import Path

CLI, LOG = Path(sys.argv[1]), Path(sys.argv[2])
SOURCE = Path(__file__).parent.parent / "crates/core/src/install/hermes/plugin.py"


class Gateway:
    """플러그인을 gateway로 읽힌 상태. `env`는 지금 도는 대화에 묶인 환경이다."""

    def __init__(self, root):
        self.root, self.env, self.hooks = root, {}, {}
        LOG.unlink(missing_ok=True)
        body = SOURCE.read_text("utf-8")
        for key, value in {
            "ROOTS": [(root / "workspaces").as_posix()],
            "CLI": CLI.as_posix(),
            "REFINE_PREFIX": "ergane-refine-",
            "REFINE_SYSTEM": "요약만",
        }.items():
            body = body.replace(f"__{key}__", json.dumps(value))
        client_env = types.ModuleType("agent.session_client_env")
        client_env.tool_env = lambda: self.env
        sys.modules["agent"] = types.ModuleType("agent")
        sys.modules["agent.session_client_env"] = client_env
        sys.argv = ["hermes", "gateway", "run"]
        module = {}
        exec(compile(body, str(SOURCE), "exec"), module)
        module["register"](self)
        self.module = module

    def register_hook(self, name, work):
        self.hooks[name] = work

    register_middleware = register_hook

    def session(self, name, workspace="ws"):
        folder = self.root / "workspaces" / workspace / "sessions" / name
        folder.mkdir(parents=True)
        (folder / "ergane-instructions.md").write_text("지시 " + name, "utf-8")

    def ask(self, conversation, request, mode="chat_completions"):
        out = self.hooks["llm_request"](session_id=conversation, api_mode=mode, request=request)
        return out and out["request"]

    def system(self, conversation):
        request = {"messages": [{"role": "system", "content": "기본"}, {"role": "user", "content": "글"}]}
        out = self.ask(conversation, request)
        return out["messages"][0]["content"] if out else "기본"

    def sent(self, count):
        for _ in range(200):
            lines = LOG.read_text("utf-8").splitlines() if LOG.exists() else []
            if len(lines) >= count:
                break
            time.sleep(0.02)
        # 폴더는 그 운영체제의 모양으로 온다.
        return [line.replace("\\", "/", line.split("|")[0].count("\\")) for line in lines]


class PluginTest(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.gw = Gateway(Path(self.dir.name))
        self.gw.session("one")

    # 잡는 결함: 프로바이더마다 다른 요청 모양에서 지시문이 빠지거나, 시스템 프롬프트를 덮어쓴다.
    def test_instructions_reach_every_request_shape(self):
        self.assertEqual(self.gw.system("chat"), "기본")  # 만든 탭을 모르는 대화
        self.gw.env = {"ERGANE_WS_SESSION": "one"}
        user = {"role": "user", "content": "글"}
        ask = self.gw.ask
        self.assertEqual(self.gw.system("chat"), "기본\n\n지시 one")
        self.assertEqual(
            ask("chat", {"messages": [user]}),
            {"messages": [{"role": "system", "content": "지시 one"}, user]},
        )
        blocks = [{"type": "text", "text": "기본"}]
        self.assertEqual(
            ask("chat", {"system": blocks, "messages": [user]}, "anthropic_messages"),
            {"system": [*blocks, {"type": "text", "text": "지시 one"}], "messages": [user]},
        )
        self.assertEqual(
            ask("chat", {"instructions": "기본", "input": []}, "codex_responses"),
            {"instructions": "기본\n\n지시 one", "input": []},
        )
        self.assertIsNone(ask("chat", {"prompt": "글"}, "new_shape"))
        self.assertIn("one|plugin-error|", self.gw.sent(1)[0].split("/ws|")[1])

    # 잡는 결함: 종료 신호가 시작 신호를 앞지른다. 하니스 내장 서브의 턴이 탭의 턴으로 기록되고 그 서브에 지시문이 붙는다.
    def test_signals_go_to_the_tab_that_started_the_turn(self):
        gw = self.gw
        gw.env = {"ERGANE_WS_SESSION": "one"}
        gw.hooks["pre_llm_call"](session_id="chat", parent_session_id=None)
        gw.hooks["pre_llm_call"](session_id="inner", parent_session_id="chat")
        self.assertEqual(gw.system("inner"), "기본")
        gw.hooks["on_session_end"](session_id="inner", interrupted=False)
        gw.hooks["on_session_end"](session_id="chat", interrupted=True, failed=True)
        lines = [line.split("/workspaces/")[1] for line in gw.sent(2)]
        self.assertEqual(
            lines,
            [
                'ws|one|pre_llm_call|{"session_id": "chat"}',
                'ws|one|on_session_end|{"session_id": "chat", "interrupted": true, "failed": true}',
            ],
        )

    # 잡는 결함: 요약에 코딩용 시스템 프롬프트와 도구가 딸려 간다.
    def test_refine_conversations_are_bare(self):
        self.gw.env = {"ERGANE_WS_SESSION": "ergane-refine-1"}
        user = {"role": "user", "content": "요약해"}
        request = {"messages": [{"role": "system", "content": "기본"}, user], "tools": [1], "tool_choice": "auto"}
        self.assertEqual(
            self.gw.ask("refine", request), {"messages": [{"role": "system", "content": "요약만"}, user]}
        )

    # 잡는 결함: Ergane가 쓰지 않은 사용자의 gateway나 할 일이 남은 gateway를 끈다. 다 쓴 gateway가 계속 떠 있다.
    def test_only_an_idle_gateway_that_ergane_used_is_stopped(self):
        busy = {"why": None}
        run, idle = types.ModuleType("gateway.run"), types.ModuleType("gateway.run_idle_exit")
        run._gateway_runner_ref = lambda: "runner"
        idle.busy_reason = lambda runner, window: busy["why"]
        status = types.ModuleType("gateway.status")
        status.write_planned_stop_marker = mark = mock.Mock(return_value=True)
        self.gw.module["IDLE_POLL_SECONDS"] = 0.002
        fakes = {
            "gateway": types.ModuleType("gateway"), "gateway.run": run, "gateway.run_idle_exit": idle,
            "gateway.status": status,
        }
        with mock.patch.dict(sys.modules, fakes), mock.patch("os.kill") as kill:
            watch = threading.Thread(target=self.gw.module["_watch_idle"], daemon=True)
            watch.start()
            time.sleep(0.05)
            mark.assert_not_called()
            busy["why"] = "messaging"
            time.sleep(0.02)
            self.gw.env = {"ERGANE_WS_SESSION": "one"}
            self.gw.system("chat")
            time.sleep(0.05)
            mark.assert_not_called()
            busy["why"] = None
            watch.join(2)
            mark.assert_called_once_with(os.getpid())
            kill.assert_not_called()


if __name__ == "__main__":
    unittest.main(argv=sys.argv[:1])
