"""Hermes 플러그인의 동작 시험. 채울 자리는 설치 때 core가 채우는 값의 모양으로 채운다."""
import json
import os
import sys
import tempfile
import time
import types
import unittest
from pathlib import Path

SOURCE = Path(__file__).parent.parent / "crates/core/src/install/hermes/plugin.py"


class Gateway:
    """플러그인을 gateway로 읽힌 상태. `env`는 지금 도는 대화에 묶인 환경이다."""

    def __init__(self, root):
        self.root, self.env, self.hooks = root, {}, {}
        self.tabs = root / "hermes-tabs"
        self.tabs.mkdir()
        self.log = root / "hooks.log"
        cli = root / "ergane"
        cli.write_text(f'#!/bin/sh\necho "$ERGANE_WS_DIR|$ERGANE_WS_SESSION|$5|$(cat)" >> "{self.log}"\n')
        cli.chmod(0o755)
        body = SOURCE.read_text("utf-8")
        for key, value in {
            "TABS": str(self.tabs),
            "ROOTS": [str(root / "workspaces")],
            "CLI": str(cli),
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

    def register_hook(self, name, work):
        self.hooks[name] = work

    register_middleware = register_hook

    def session(self, name, workspace="ws"):
        folder = self.root / "workspaces" / workspace / "sessions" / name
        folder.mkdir(parents=True)
        (folder / "ergane-instructions.md").write_text("지시 " + name, "utf-8")

    def view(self, session, conversation):
        (self.tabs / session).write_text(json.dumps({"session_id": conversation}), "utf-8")

    def ask(self, conversation, request, mode="chat_completions"):
        out = self.hooks["llm_request"](session_id=conversation, api_mode=mode, request=request)
        return out and out["request"]

    def system(self, conversation):
        request = {"messages": [{"role": "system", "content": "기본"}, {"role": "user", "content": "글"}]}
        out = self.ask(conversation, request)
        return out["messages"][0]["content"] if out else "기본"

    def sent(self, count):
        for _ in range(200):
            lines = self.log.read_text("utf-8").splitlines() if self.log.exists() else []
            if len(lines) >= count:
                return lines
            time.sleep(0.02)
        return lines


class PluginTest(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.gw = Gateway(Path(self.dir.name))
        for name in ("one", "two"):
            self.gw.session(name)

    # 잡는 결함: 프로바이더마다 다른 요청 모양에서 지시문이 빠지거나, 시스템 프롬프트를 덮어쓴다.
    def test_instructions_reach_every_request_shape(self):
        self.gw.view("one", "chat")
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

    # 잡는 결함: 화면에서 `/resume`으로 옮긴 대화의 지시문과 신호가 그 대화를 만든 다른 탭으로 가거나 빠진다.
    def test_the_screen_that_shows_the_conversation_decides_the_tab(self):
        gw = self.gw
        gw.env = {"ERGANE_WS_SESSION": "one"}
        self.assertEqual(gw.system("chat"), "기본\n\n지시 one")  # 보는 화면을 아직 모른다
        gw.view("two", "chat")
        self.assertEqual(gw.system("chat"), "기본\n\n지시 two")
        gw.view("one", "chat")
        os.utime(gw.tabs / "one", (1, 1))
        self.assertEqual(gw.system("chat"), "기본\n\n지시 one")  # 둘이 보면 만든 탭
        gw.env = {}
        self.assertEqual(gw.system("chat"), "기본\n\n지시 two")  # 만든 탭을 모르면 나중에 옮겨 온 탭
        self.assertEqual(gw.system("outside"), "기본")

    # 잡는 결함: 종료 신호가 시작 신호를 앞지르거나, 화면이 옮겨 간 뒤의 종료가 다른 탭으로 간다. 하니스 내장 서브의 턴이 탭의
    # 턴으로 기록되고 그 서브에 지시문이 붙는다.
    def test_signals_go_to_the_tab_that_started_the_turn(self):
        gw = self.gw
        gw.env = {"ERGANE_WS_SESSION": "one"}
        gw.view("one", "chat")
        gw.hooks["pre_llm_call"](session_id="chat", parent_session_id=None)
        gw.hooks["pre_llm_call"](session_id="inner", parent_session_id="chat")
        self.assertEqual(gw.system("inner"), "기본")
        gw.hooks["on_session_end"](session_id="inner", interrupted=False)
        gw.view("one", "other")
        gw.view("two", "chat")
        gw.hooks["on_session_end"](session_id="chat", interrupted=True)
        lines = [line.split("/workspaces/")[1] for line in gw.sent(2)]
        self.assertEqual(
            lines,
            [
                'ws|one|pre_llm_call|{"session_id": "chat"}',
                'ws|one|on_session_end|{"session_id": "chat", "interrupted": true}',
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


if __name__ == "__main__":
    unittest.main()
