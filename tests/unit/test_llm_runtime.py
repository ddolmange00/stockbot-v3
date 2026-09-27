"""The shared local-LLM runtime (stockbot.analysis.llm_runtime) — on demand, one at a time, gaps.

No network and no model: the Ollama endpoints, the server start and the Ollaya classifier are
injected stubs. What is pinned: a generation call asks the server to unload the model when it
answers (``keep_alive: 0``) under the machine-wide lock; a session holds the lock once and unloads
at exit even on error; a job that makes no call never locks or loads; a second process holding the
lock makes the caller give up with a stated reason after the bounded wait; a down server is started
once and a server that cannot start is a stated gap; a classification below the threshold is
"undecided", never a label; the session brief uses the same runtime.
"""
from __future__ import annotations

import contextlib
import subprocess
import sys
import textwrap
import time
from pathlib import Path

import pytest

from stockbot.analysis import llm_runtime, session_brief
from stockbot.analysis.llm_runtime import (
    Classification,
    LlmBusy,
    LlmUnavailable,
    OllamaSession,
    classify_choice,
    ensure_ollama,
    generation_lock,
    ollama_chat,
)

REPO = Path(__file__).resolve().parents[2]
TAGS = {"models": [{"name": "gemma4:12b"}]}


class Recorder:
    def __init__(self, answer=None, fail: Exception | None = None):
        self.calls: list[tuple[str, dict, float]] = []
        self.answer = answer if answer is not None else {"message": {"content": "{}"}}
        self.fail = fail

    def __call__(self, url, body, timeout):
        self.calls.append((url, body, timeout))
        if self.fail is not None:
            raise self.fail
        return self.answer


@contextlib.contextmanager
def counted(events: list[str]):
    events.append("lock")
    try:
        yield
    finally:
        events.append("unlock")


# ── Ollama availability ────────────────────────────────────────────────────────

def test_running_server_with_the_model_is_available_and_nothing_is_started():
    started: list[int] = []
    answer = ensure_ollama("gemma4:12b", tags_fn=lambda: TAGS, start_fn=lambda: started.append(1))
    assert answer.available and not answer.started_server and started == []


def test_a_down_server_is_started_once_and_waited_for():
    state = {"up": False}
    started: list[int] = []

    def tags():
        if not state["up"]:
            raise ConnectionRefusedError
        return TAGS

    def start():
        started.append(1)
        state["up"] = True

    answer = ensure_ollama("gemma4:12b", tags_fn=tags, start_fn=start, sleep=lambda _s: None)
    assert answer.available and answer.started_server and started == [1]


def test_a_server_that_cannot_start_or_lacks_the_model_is_a_stated_gap():
    def refused():
        raise ConnectionRefusedError

    def no_exe():
        raise LlmUnavailable("Ollama 실행 파일을 찾지 못함")

    assert "실행 파일" in ensure_ollama("gemma4:12b", tags_fn=refused, start_fn=no_exe).reason
    ticks = iter(range(0, 1000, 10))
    silent = ensure_ollama("gemma4:12b", tags_fn=refused, start_fn=lambda: None, wait_sec=15,
                           sleep=lambda _s: None, clock=lambda: float(next(ticks)))
    assert silent.status == "UNAVAILABLE" and "응답 없음" in silent.reason and silent.started_server
    missing = ensure_ollama("gemma4:12b", tags_fn=lambda: {"models": [{"name": "qwen3:8b"}]},
                            start_fn=lambda: None)
    assert missing.status == "UNAVAILABLE" and "gemma4:12b" in missing.reason


# ── generation ────────────────────────────────────────────────────────────────

def test_one_call_unloads_the_model_when_it_answers_under_the_lock():
    events: list[str] = []
    post = Recorder()
    ollama_chat("gemma4:12b", [{"role": "user", "content": "x"}], {"type": "object"},
                post_fn=post, lock=lambda: counted(events))
    (url, body, _timeout), = post.calls
    assert url.endswith("/api/chat")
    assert body["keep_alive"] == 0 and body["think"] is False and body["stream"] is False
    assert body["format"] == {"type": "object"}
    assert events == ["lock", "unlock"]


def test_a_session_locks_once_keeps_the_model_between_calls_and_unloads_at_exit_even_on_error():
    events: list[str] = []
    post = Recorder()
    with pytest.raises(RuntimeError), OllamaSession("gemma4:12b", post_fn=post, lock=lambda: counted(events)) as s:
        s.chat("gemma4:12b", [], {})
        s.chat("gemma4:12b", [], {})
        raise RuntimeError("job failed after two calls")
    chats = [body for url, body, _ in post.calls if url.endswith("/api/chat")]
    unloads = [body for url, body, _ in post.calls if url.endswith("/api/generate")]
    assert [b["keep_alive"] for b in chats] == [llm_runtime.SESSION_KEEP_ALIVE] * 2
    assert unloads == [{"model": "gemma4:12b", "keep_alive": 0}]
    assert events == ["lock", "unlock"]


def test_a_session_without_a_call_never_locks_or_loads():
    events: list[str] = []
    post = Recorder()
    with OllamaSession("gemma4:12b", post_fn=post, lock=lambda: counted(events)):
        pass
    assert post.calls == [] and events == []


def test_another_process_holding_the_lock_makes_the_caller_give_up_with_a_reason(tmp_path):
    lock = tmp_path / "generate.lock"
    holder = subprocess.Popen(
        [sys.executable, "-c", textwrap.dedent(f"""
            import sys, time
            sys.path.insert(0, {str(REPO)!r})
            from stockbot.shared.utils.file_lock import try_lock_exclusive
            handle = open({str(lock)!r}, "a+", encoding="utf-8")
            assert try_lock_exclusive(handle)
            print("held", flush=True)
            time.sleep(20)
        """)],
        stdout=subprocess.PIPE, text=True,
    )
    try:
        assert holder.stdout.readline().strip() == "held"
        started = time.monotonic()
        with pytest.raises(LlmBusy, match="다른 작업"), generation_lock(wait_sec=1.0, path=lock):
            pass
        assert time.monotonic() - started < 10
    finally:
        holder.kill()
        holder.wait()
    with generation_lock(wait_sec=5.0, path=lock):  # released with the process
        pass


# ── Ollaya classification ─────────────────────────────────────────────────────

CRITERIA = {"positive": "favourable", "negative": "unfavourable", "neutral": "neither"}


def _answer(choice, confidence):
    return {"answers": {"direction": {"type": "choice", "choice": choice, "confidence": confidence,
                                      "probabilities": {"positive": confidence, "negative": 0.01}}}}


def test_classification_is_a_label_only_at_or_above_the_threshold():
    post = Recorder(_answer("positive", 0.9468))
    decided = classify_choice({"document": "x"}, question_id="direction", instructions="i",
                              criteria=CRITERIA, threshold=0.7, post_fn=post)
    assert (decided.status, decided.label, decided.confidence) == ("DECIDED", "positive", 0.9468)
    (url, body, _), = post.calls
    assert url == llm_runtime.OLLAYA_URL and body["model"] == "laya:multilingual"
    assert body["questions"]["direction"]["type"] == "choice"
    low = classify_choice("x", question_id="direction", instructions="i", criteria=CRITERIA,
                          threshold=0.7, post_fn=Recorder(_answer("negative", 0.55)))
    assert (low.status, low.label) == ("UNDECIDED", None) and "0.55" in low.reason
    down = classify_choice("x", question_id="direction", instructions="i", criteria=CRITERIA,
                           post_fn=Recorder(fail=ConnectionRefusedError()))
    assert down.status == "UNAVAILABLE" and "Ollaya" in down.reason
    odd = classify_choice("x", question_id="direction", instructions="i", criteria=CRITERIA,
                          post_fn=Recorder(_answer("buy", 0.99)))
    assert odd.status == "UNAVAILABLE"
    assert isinstance(decided, Classification)


# ── the session brief uses the same runtime ──────────────────────────────────

def test_session_brief_generation_goes_through_the_runtime(monkeypatch, tmp_path):
    monkeypatch.setenv(llm_runtime.GENERATE_LOCK_ENV, str(tmp_path / "g.lock"))
    monkeypatch.setattr(llm_runtime, "ensure_ollama", lambda model: llm_runtime.Availability(
        "UNAVAILABLE", model, "Ollama 서버를 시작했지만 30초 안에 응답 없음"))
    with pytest.raises(LlmUnavailable, match="응답 없음"):
        session_brief.ollama_chat("gemma4:12b", [], {})
    post = Recorder({"message": {"content": "{}"}})
    monkeypatch.setattr(llm_runtime, "ensure_ollama",
                        lambda model: llm_runtime.Availability("AVAILABLE", model, None))
    monkeypatch.setattr(llm_runtime, "_post", post)
    session_brief.ollama_chat("gemma4:12b", [{"role": "user", "content": "x"}], {"type": "object"})
    (_url, body, timeout), = post.calls
    assert body["keep_alive"] == 0 and timeout == 600.0
