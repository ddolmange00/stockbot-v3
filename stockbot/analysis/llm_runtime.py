"""The one local-LLM runtime for the Python producers (session briefs · semantic producers).

Owner decision 2026-09-27: generative text uses the local Ollama model (``gemma4:12b``, 13.5 to 15 GB
when loaded) **on demand** — loaded for a job's calls and unloaded right after, never resident — and
typed labels (direction / tone) may use Ollaya's calibrated classifier, shown only above a stated
confidence. Neither is a trading input.

**Ollama (generation)**

* :func:`ensure_ollama` — the server answers ``/api/tags`` and lists the model; a server that is not
  running is started (``ollama serve``, detached) and waited for; a server that cannot be started or
  lacks the model is ``UNAVAILABLE`` with the reason (callers write that reason as the gap).
* One machine-wide generation lock (a lock file, :data:`GENERATE_LOCK_ENV` overrides its path) so two
  jobs never have the model loaded at the same time; waiting is bounded (:data:`LOCK_WAIT_SEC`) and a
  timeout is :class:`LlmBusy` — a gap, not a retry storm.
* :func:`ollama_chat` — one schema-forced call: lock → request with ``keep_alive: 0`` (the server
  unloads the model as soon as it answers) → unlock.
* :class:`OllamaSession` — a job's batch: the lock is taken at the first call, calls keep the model
  for :data:`SESSION_KEEP_ALIVE` between them, and leaving the session unloads it at once
  (``keep_alive: 0`` with no prompt) and releases the lock — even on error.

**Ollaya (classification)** — :func:`classify_choice` asks one ``choice`` question at
``/v1/systemone`` (``laya:multilingual``) and returns the calibrated probabilities; the label is
used only when ``confidence ≥ threshold`` (:data:`CLASSIFY_MIN_CONFIDENCE`), otherwise the answer is
``UNDECIDED`` (shown as "판단 보류"). An unreachable server is ``UNAVAILABLE``.
"""
from __future__ import annotations

import contextlib
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from collections.abc import Callable, Iterator, Mapping
from dataclasses import dataclass, field
from pathlib import Path
from typing import IO, Any

import httpx

from stockbot.shared.local_llm import (
    DEFAULT_CLASSIFIER_MODEL,
    DEFAULT_LOCAL_LLM_CONTEXT_TOKENS,
    DEFAULT_LOCAL_LLM_MODEL,
    OLLAMA_CHAT_URL,
    OLLAYA_DECIDE_URL,
)
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock

OLLAMA_BASE_URL = OLLAMA_CHAT_URL.rsplit("/api/", 1)[0]
OLLAMA_TAGS_URL = f"{OLLAMA_BASE_URL}/api/tags"
OLLAMA_GENERATE_URL = f"{OLLAMA_BASE_URL}/api/generate"
OLLAYA_URL = OLLAYA_DECIDE_URL
OLLAYA_MODEL = DEFAULT_CLASSIFIER_MODEL
#: A label below this calibrated confidence is not shown as a label ("판단 보류"). Ollaya's own
#: guide acts at ≥ 0.6; an explanation shown to a person asks for more.
CLASSIFY_MIN_CONFIDENCE = 0.70
GENERATE_LOCK_ENV = "STOCKBOT_LLM_LOCK"
OLLAMA_EXE_ENV = "OLLAMA_EXE"
PROBE_TIMEOUT_SEC = 5.0
CHAT_TIMEOUT_SEC = 300.0
CLASSIFY_TIMEOUT_SEC = 60.0
LOCK_WAIT_SEC = 900.0
SERVER_START_WAIT_SEC = 30.0
SESSION_KEEP_ALIVE = "2m"
_LOCK_POLL_SEC = 0.5

ChatFn = Callable[[str, list[dict[str, str]], dict[str, Any]], Mapping[str, Any]]
PostFn = Callable[[str, dict[str, Any], float], Mapping[str, Any]]
TagsFn = Callable[[], Mapping[str, Any]]
StartFn = Callable[[], None]


class LlmUnavailable(RuntimeError):
    """The local LLM cannot answer (server down, model missing). The message is the gap reason."""


class LlmBusy(LlmUnavailable):
    """Another job holds the generation lock past :data:`LOCK_WAIT_SEC`."""


def _post(url: str, body: dict[str, Any], timeout: float) -> Mapping[str, Any]:
    response = httpx.post(url, json=body, timeout=timeout)
    response.raise_for_status()
    answer = response.json()
    return answer if isinstance(answer, Mapping) else {}


def _tags() -> Mapping[str, Any]:
    response = httpx.get(OLLAMA_TAGS_URL, timeout=PROBE_TIMEOUT_SEC)
    response.raise_for_status()
    answer = response.json()
    return answer if isinstance(answer, Mapping) else {}


def ollama_executable() -> str | None:
    """``OLLAMA_EXE``, else ``ollama`` on PATH, else the Windows per-user install."""
    declared = os.environ.get(OLLAMA_EXE_ENV)
    if declared and Path(declared).is_file():
        return declared
    found = shutil.which("ollama")
    if found:
        return found
    local = os.environ.get("LOCALAPPDATA")
    if local:
        candidate = Path(local) / "Programs" / "Ollama" / "ollama.exe"
        if candidate.is_file():
            return str(candidate)
    return None


def _start_server() -> None:
    exe = ollama_executable()
    if exe is None:
        raise LlmUnavailable("Ollama 실행 파일을 찾지 못함(OLLAMA_EXE·PATH·기본 설치 경로)")
    flags = 0
    if sys.platform == "win32":
        flags = subprocess.DETACHED_PROCESS | subprocess.CREATE_NEW_PROCESS_GROUP  # type: ignore[attr-defined]
    subprocess.Popen(
        [exe, "serve"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL, creationflags=flags, close_fds=True,
    )


@dataclass(frozen=True)
class Availability:
    status: str  # AVAILABLE | UNAVAILABLE
    model: str
    reason: str | None
    started_server: bool = False

    @property
    def available(self) -> bool:
        return self.status == "AVAILABLE"


def _has_model(tags: Mapping[str, Any], model: str) -> bool:
    names = {
        str(item.get("name") or item.get("model") or "")
        for item in tags.get("models") or [] if isinstance(item, Mapping)
    }
    return model in names or f"{model}:latest" in names


def ensure_ollama(
    model: str = DEFAULT_LOCAL_LLM_MODEL,
    *,
    tags_fn: TagsFn | None = None,
    start_fn: StartFn | None = None,
    wait_sec: float = SERVER_START_WAIT_SEC,
    sleep: Callable[[float], None] = time.sleep,
    clock: Callable[[], float] = time.monotonic,
) -> Availability:
    """The server answers and has the model — starting the server once if it is not running."""
    tags_fn = tags_fn or _tags
    try:
        tags = tags_fn()
    except Exception:
        try:
            (start_fn or _start_server)()
        except LlmUnavailable as exc:
            return Availability("UNAVAILABLE", model, str(exc))
        except Exception as exc:
            return Availability("UNAVAILABLE", model, f"Ollama 서버 시작 실패({type(exc).__name__})")
        deadline = clock() + wait_sec
        while True:
            try:
                tags = tags_fn()
                break
            except Exception as exc:
                if clock() >= deadline:
                    return Availability(
                        "UNAVAILABLE", model,
                        f"Ollama 서버를 시작했지만 {wait_sec:.0f}초 안에 응답 없음({type(exc).__name__})",
                        started_server=True,
                    )
                sleep(1.0)
        if not _has_model(tags, model):
            return Availability("UNAVAILABLE", model, f"로컬 LLM 에 모델 {model} 없음", True)
        return Availability("AVAILABLE", model, None, started_server=True)
    if not _has_model(tags, model):
        return Availability("UNAVAILABLE", model, f"로컬 LLM 에 모델 {model} 없음")
    return Availability("AVAILABLE", model, None)


# ── the generation lock ──────────────────────────────────────────────────────────

_THREAD_LOCK = threading.Lock()


def generate_lock_path() -> Path:
    declared = os.environ.get(GENERATE_LOCK_ENV)
    return Path(declared) if declared else Path(tempfile.gettempdir()) / "stockbot-llm-generate.lock"


@contextlib.contextmanager
def generation_lock(
    *, wait_sec: float = LOCK_WAIT_SEC, path: Path | None = None,
    clock: Callable[[], float] = time.monotonic, sleep: Callable[[float], None] = time.sleep,
) -> Iterator[None]:
    """Machine-wide: one process at a time loads the generation model. Bounded wait."""
    target = path or generate_lock_path()
    target.parent.mkdir(parents=True, exist_ok=True)
    if not _THREAD_LOCK.acquire(timeout=wait_sec):
        raise LlmBusy("로컬 LLM 을 이 프로세스의 다른 작업이 쓰는 중 — 대기 시간 초과")
    handle: IO[str] | None = None
    try:
        handle = target.open("a+", encoding="utf-8")
        deadline = clock() + wait_sec
        while not try_lock_exclusive(handle):
            if clock() >= deadline:
                raise LlmBusy(f"로컬 LLM 을 다른 작업이 쓰는 중 — {wait_sec:.0f}초 대기 초과")
            sleep(_LOCK_POLL_SEC)
        try:
            yield
        finally:
            unlock(handle)
    finally:
        if handle is not None:
            handle.close()
        _THREAD_LOCK.release()


# ── Ollama generation ────────────────────────────────────────────────────────────

def _chat_body(model: str, messages: list[dict[str, str]], schema: dict[str, Any],
               keep_alive: str | int, options: Mapping[str, Any] | None) -> dict[str, Any]:
    return {
        "model": model,
        "messages": messages,
        "format": schema,
        "stream": False,
        "think": False,  # schema JSON path — thinking tokens eat the reserve (local_llm note)
        "keep_alive": keep_alive,
        "options": dict(options or {"temperature": 0.2, "num_ctx": DEFAULT_LOCAL_LLM_CONTEXT_TOKENS}),
    }


def unload(model: str, *, post_fn: PostFn | None = None) -> None:
    """Ask the server to drop ``model`` now (``keep_alive: 0`` with no prompt). Best effort."""
    with contextlib.suppress(Exception):
        (post_fn or _post)(OLLAMA_GENERATE_URL, {"model": model, "keep_alive": 0}, PROBE_TIMEOUT_SEC * 6)


def ollama_chat(
    model: str, messages: list[dict[str, str]], schema: dict[str, Any], *,
    options: Mapping[str, Any] | None = None, timeout: float = CHAT_TIMEOUT_SEC,
    post_fn: PostFn | None = None, lock: Callable[[], contextlib.AbstractContextManager[None]] | None = None,
) -> Mapping[str, Any]:
    """One on-demand call: generation lock → answer → the model unloads (``keep_alive: 0``)."""
    with (lock or generation_lock)():
        return (post_fn or _post)(OLLAMA_CHAT_URL, _chat_body(model, messages, schema, 0, options), timeout)


@dataclass
class OllamaSession:
    """A job's batch of generation calls: one lock, the model kept between calls, unloaded at exit.

    ``with OllamaSession(model) as session: produce(..., chat_fn=session.chat)`` — the lock is taken
    only if a call is made (a job whose digests are all cached never loads the model).
    """

    model: str = DEFAULT_LOCAL_LLM_MODEL
    options: Mapping[str, Any] | None = None
    timeout: float = CHAT_TIMEOUT_SEC
    post_fn: PostFn | None = None
    lock: Callable[[], contextlib.AbstractContextManager[None]] | None = None
    calls: int = 0
    _held: contextlib.ExitStack | None = field(default=None, repr=False)

    def __enter__(self) -> OllamaSession:
        return self

    def chat(self, model: str, messages: list[dict[str, str]], schema: dict[str, Any]) -> Mapping[str, Any]:
        if self._held is None:
            stack = contextlib.ExitStack()
            stack.enter_context((self.lock or generation_lock)())
            self._held = stack
        self.calls += 1
        return (self.post_fn or _post)(
            OLLAMA_CHAT_URL, _chat_body(model, messages, schema, SESSION_KEEP_ALIVE, self.options),
            self.timeout,
        )

    def __exit__(self, *exc: object) -> None:
        if self._held is None:
            return
        try:
            unload(self.model, post_fn=self.post_fn)
        finally:
            self._held.close()
            self._held = None


# ── Ollaya classification ────────────────────────────────────────────────────────

@dataclass(frozen=True)
class Classification:
    status: str  # DECIDED | UNDECIDED | UNAVAILABLE
    label: str | None
    confidence: float | None
    probabilities: Mapping[str, float]
    threshold: float
    model: str
    reason: str | None

    def to_dict(self) -> dict[str, Any]:
        return {
            "status": self.status, "label": self.label, "confidence": self.confidence,
            "probabilities": dict(self.probabilities), "threshold": self.threshold,
            "model": self.model, "reason": self.reason,
        }


def classify_choice(
    state: Mapping[str, Any] | str,
    *,
    question_id: str,
    instructions: str,
    criteria: Mapping[str, str],
    threshold: float = CLASSIFY_MIN_CONFIDENCE,
    model: str = OLLAYA_MODEL,
    post_fn: PostFn | None = None,
    timeout: float = CLASSIFY_TIMEOUT_SEC,
) -> Classification:
    """One calibrated ``choice``: the label only at ``confidence ≥ threshold``."""
    body = {"model": model, "state": state, "questions": {
        question_id: {"type": "choice", "instructions": instructions, "criteria": dict(criteria)},
    }}
    try:
        answer = (post_fn or _post)(OLLAYA_URL, body, timeout)
    except Exception as exc:
        return Classification("UNAVAILABLE", None, None, {}, threshold, model,
                              f"로컬 분류기(Ollaya) 응답 없음({type(exc).__name__})")
    block = (answer.get("answers") or {}).get(question_id) if isinstance(answer, Mapping) else None
    if not isinstance(block, Mapping):
        return Classification("UNAVAILABLE", None, None, {}, threshold, model,
                              "로컬 분류기 응답에 답이 없음")
    choice = block.get("choice")
    try:
        confidence = float(block.get("confidence"))
    except (TypeError, ValueError):
        confidence = None
    probabilities = {
        str(k): float(v) for k, v in (block.get("probabilities") or {}).items()
        if isinstance(v, int | float) and not isinstance(v, bool)
    }
    if choice not in criteria or confidence is None or confidence != confidence:
        return Classification("UNAVAILABLE", None, None, probabilities, threshold, model,
                              "로컬 분류기 응답이 선택지 밖이거나 확신도가 없음")
    if confidence < threshold:
        return Classification("UNDECIDED", None, round(confidence, 4), probabilities, threshold, model,
                              f"확신도 {confidence:.2f} < 기준 {threshold:.2f} — 판단 보류")
    return Classification("DECIDED", str(choice), round(confidence, 4), probabilities, threshold, model, None)


__all__ = [
    "CLASSIFY_MIN_CONFIDENCE",
    "OLLAYA_MODEL",
    "OLLAYA_URL",
    "Availability",
    "Classification",
    "LlmBusy",
    "LlmUnavailable",
    "OllamaSession",
    "classify_choice",
    "ensure_ollama",
    "generation_lock",
    "ollama_chat",
    "ollama_executable",
    "unload",
]
