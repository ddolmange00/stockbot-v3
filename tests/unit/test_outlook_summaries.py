"""종목 종합 전망 해설 (``stockbot.analysis.outlook_summary`` + ``data_jobs/outlook_summaries.py``).

What is under test: the explanation cites a known fact in every sentence, uses no number its
citations do not hold, gives no advice, follows the topic order and is dropped whole otherwise (no
template); the queue job shares its schema with the Rust desk, explains a bundle once, and leaves a
reason — not text — when the model is unavailable.
"""
from __future__ import annotations

import importlib.util
import json
import re
import sys
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.analysis import outlook_summary as osum

_REPO = Path(__file__).resolve().parents[2]
_JOBS = _REPO / "scripts" / "ops" / "data_jobs"
sys.path.insert(0, str(_JOBS))

import _common  # noqa: E402

_NOW = datetime(2026, 9, 28, 13, 0, tzinfo=UTC)

FACTS = [
    {"id": "bars.last", "group": "bars", "text": "마지막 완료 일봉 2026-09-23 종가 286,500 (lake 완료 일봉 264개)",
     "as_of": "2026-09-23", "source": "LAKE_D1"},
    {"id": "pattern.trend.aligned", "group": "pattern",
     "text": "이동평균 정배열(SMA50 > SMA150 > SMA200) 충족 — SMA50 255,400 · SMA150 252,183 · SMA200 222,464",
     "as_of": "2026-09-23", "source": "RUNNER_KERNEL"},
    {"id": "pattern.breakout", "group": "pattern", "text": "최근 5거래일 안 돌파 검출 없음 — 52주 신고가 돌파: 마지막 일봉 미발화",
     "as_of": "2026-09-23", "source": "RUNNER_KERNEL"},
    {"id": "scenario.s04", "group": "scenario", "text": "S04 스윙 돌파 시나리오 불성립(NO_LIVE_DETECTION) — 검출이 없음",
     "as_of": "2026-09-23", "source": "S04_PACKAGE"},
    {"id": "horizon.compare", "group": "horizon",
     "text": "지평 비교 규칙: 판단 없음 — 1·2위 차이 4.1점 < 10점 — 동점권, 판단 없음", "as_of": None, "source": "RULE"},
    {"id": "gem.grade", "group": "gem", "text": "꿀종목 등급 판정 불가 — 꿀종목 입력 스냅샷 없음", "as_of": None,
     "source": "ACC_INPUTS"},
]
PACKET = {"market": "KR", "symbol": "005930", "name": "삼성전자", "decision_date": "2026-09-28",
          "last_trade_date": "2026-09-23", "facts": FACTS}


def good_answer() -> dict:
    return {
        "paragraphs": [
            {"topic": "PATTERN", "sentences": [
                {"text": "SMA50 255,400 이 SMA150 252,183 과 SMA200 222,464 위에 있어 이동평균이 정배열이다.",
                 "fact_ids": ["pattern.trend.aligned"]},
                {"text": "최근 5거래일 안에는 돌파 검출이 없다.", "fact_ids": ["pattern.breakout"]},
            ]},
            {"topic": "SCENARIO", "sentences": [
                {"text": "돌파 검출이 없어 스윙 돌파 시나리오는 지금 성립하지 않는다.", "fact_ids": ["scenario.s04"]},
            ]},
            {"topic": "HORIZON", "sentences": [
                {"text": "스윙과 중장기 점수 차이가 4.1점으로 작아 어느 관점이 유리한지는 판단하지 않는다.",
                 "fact_ids": ["horizon.compare"]},
            ]},
            {"topic": "HIDDEN_GEM", "sentences": [
                {"text": "꿀종목 여부는 입력 자료가 없어 판정할 수 없다.", "fact_ids": ["gem.grade"]},
            ]},
        ],
        "caveats": "",
    }


def body(answer: dict) -> dict:
    return {"message": {"content": json.dumps(answer, ensure_ascii=False)}, "done_reason": "stop"}


def facts():
    return osum.facts_of(PACKET)


def test_a_cited_answer_is_kept_sentence_by_sentence():
    out = osum.validate(good_answer(), facts())
    assert [p["topic"] for p in out["paragraphs"]] == ["PATTERN", "SCENARIO", "HORIZON", "HIDDEN_GEM"]
    assert out["paragraphs"][0]["sentences"][0]["fact_ids"] == ["pattern.trend.aligned"]
    assert out["paragraphs"][0]["label"] == "차트 패턴"
    assert out["caveats"] is None


@pytest.mark.parametrize(
    ("edit", "why"),
    [
        (lambda a: a["paragraphs"][0]["sentences"][0].update(fact_ids=["made.up"]), "목록에 없는"),
        (lambda a: a["paragraphs"][0]["sentences"][0].update(fact_ids=[]), "근거 fact_id"),
        # 300,000 is in no cited fact: an invented number drops the whole answer.
        (lambda a: a["paragraphs"][0]["sentences"][0].update(text="종가 300,000 은 정배열이다."), "수치 300000"),
        (lambda a: a["paragraphs"][1]["sentences"][0].update(text="지금 매수하세요."), "권유 어휘"),
        (lambda a: a["paragraphs"][1]["sentences"][0].update(text="NO_LIVE_DETECTION 이다."), "영어 코드명"),
        (lambda a: a["paragraphs"].reverse(), "순서"),
        (lambda a: a["paragraphs"].__setitem__(slice(1, None), []), "문단이"),
        # A HORIZON paragraph citing only a gem fact does not speak to its topic.
        (lambda a: a["paragraphs"][2]["sentences"][0].update(
            text="어느 관점이 유리한지는 판단하지 않는다.", fact_ids=["gem.grade"]), "자기 주제"),
    ],
)
def test_an_answer_out_of_contract_is_dropped_whole(edit, why):
    answer = good_answer()
    edit(answer)
    with pytest.raises(osum.SummaryUnusable, match=re.escape(why) if why.isascii() else why):
        osum.validate(answer, facts())


def test_the_schema_binds_ids_and_topics():
    schema = osum.output_schema([f.fact_id for f in facts()])
    paragraph = schema["properties"]["paragraphs"]["items"]
    assert paragraph["properties"]["topic"]["enum"] == list(osum.TOPICS)
    ids = paragraph["properties"]["sentences"]["items"]["properties"]["fact_ids"]
    assert ids["items"]["enum"] == [f["id"] for f in FACTS] and ids["minItems"] == 1


def test_a_rejected_answer_is_asked_once_more_with_its_reason():
    calls: list[list[dict]] = []
    answers = [body({"paragraphs": [], "caveats": ""}), body(good_answer())]

    def chat(model, messages, schema):
        calls.append(messages)
        return answers[len(calls) - 1]

    out = osum.explain(PACKET, chat=chat, model="m")
    assert out.status == "PRODUCED" and out.attempts == 2
    assert "직전 답은 규칙 위반으로 버렸다" in calls[1][1]["content"]
    assert out.summary["paragraphs"][3]["topic"] == "HIDDEN_GEM"


def test_no_model_means_no_text_only_a_reason():
    def down(model, messages, schema):
        raise ConnectionError("Ollama 서버 응답 없음")

    out = osum.explain(PACKET, chat=down, model="m")
    assert out.status == "LLM_UNAVAILABLE" and out.summary is None
    assert "ConnectionError" in out.reason

    def always_bad(model, messages, schema):
        return body({"paragraphs": [], "caveats": ""})

    out = osum.explain(PACKET, chat=always_bad, model="m")
    assert out.status == "LLM_UNAVAILABLE" and out.summary is None and out.attempts == 2
    assert out.reason.startswith("AI 요약 폐기")


# ── the job ──────────────────────────────────────────────────────────────────


def _load():
    spec = importlib.util.spec_from_file_location("data_job_outlook_summaries", _JOBS / "outlook_summaries.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _rust_ddl() -> str:
    source = (_REPO / "rust" / "stock-host" / "src" / "surface_http" / "outlook.rs").read_text(encoding="utf-8")
    source = source.replace("\r\n", "\n")
    start = source.index('pub const DDL: &str = "\\\n') + len('pub const DDL: &str = "\\\n')
    return source[start:source.index('";\n', start)]


def test_the_job_and_the_desk_server_share_one_queue_schema():
    assert _rust_ddl() == _load().DDL


class FakeSession:
    def __init__(self, answers):
        self.answers = list(answers)
        self.calls = 0
        self.exited = False

    def chat(self, model, messages, schema):
        self.calls += 1
        return self.answers.pop(0)

    def __exit__(self, *exc):
        self.exited = True


@pytest.fixture
def in_process(monkeypatch, tmp_path):
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(_common, "FENCE_BASELINE", frozenset(_common.retired_modules_loaded()))
    return tmp_path


def _data(digest: str) -> dict:
    return {"market": "KR", "symbol": "005930", "name": "삼성전자", "facts_digest": digest,
            "basis": {"decision_date": "2026-09-28", "last_trade_date": "2026-09-23"},
            "conclusions": {}, "facts": FACTS}


def test_a_bundle_is_explained_once_and_the_model_is_released(in_process):
    module = _load()
    db = in_process / "q" / "outlook_summaries.sqlite"
    conn = module.open_queue(db)
    module.enqueue_packet(conn, _data("d1"), int(_NOW.timestamp() * 1e6))
    conn.close()
    session = FakeSession([body(good_answer())])
    argv = ["--cwd", str(in_process), "--db", str(db)]
    assert module.main(argv, now_fn=lambda: _NOW, chat_session=lambda model: session) == _common.EXIT_OK
    assert session.calls == 1 and session.exited
    conn = module.open_queue(db)
    state, detail = conn.execute("SELECT state, detail FROM requests").fetchone()
    assert (state, detail) == ("DONE", None)
    status, summary, prompt = conn.execute(
        "SELECT status, summary_json, prompt_revision FROM summaries").fetchone()
    assert status == "PRODUCED" and prompt == osum.PROMPT_REVISION
    assert json.loads(summary)["paragraphs"][0]["topic"] == "PATTERN"
    # The same bundle asked again: answered from the store, no model call.
    module.enqueue_packet(conn, _data("d1"), int(_NOW.timestamp() * 1e6) + 1)
    conn.close()
    again = FakeSession([])
    assert module.main(argv, now_fn=lambda: _NOW, chat_session=lambda model: again) == _common.EXIT_OK
    assert again.calls == 0
    conn = module.open_queue(db)
    assert [r[0] for r in conn.execute("SELECT state FROM requests ORDER BY requested_at_us")] == ["DONE", "DONE"]
    conn.close()


def test_an_unavailable_model_leaves_a_reason_and_a_failed_request(in_process):
    module = _load()
    db = in_process / "q" / "outlook_summaries.sqlite"
    conn = module.open_queue(db)
    module.enqueue_packet(conn, _data("d9"), int(_NOW.timestamp() * 1e6))
    conn.close()

    def no_model(model):
        raise RuntimeError("로컬 LLM 에 모델 없음")

    argv = ["--cwd", str(in_process), "--db", str(db)]
    assert module.main(argv, now_fn=lambda: _NOW, chat_session=no_model) == _common.EXIT_PROVIDER
    conn = module.open_queue(db)
    assert conn.execute("SELECT state FROM requests").fetchone()[0] == "FAILED"
    status, reason, summary = conn.execute(
        "SELECT status, status_reason, summary_json FROM summaries").fetchone()
    assert status == "LLM_UNAVAILABLE" and "모델 없음" in reason and summary is None
    conn.close()


def test_an_empty_queue_touches_no_model(in_process):
    module = _load()
    db = in_process / "q" / "outlook_summaries.sqlite"

    def never(model):
        raise AssertionError("an empty queue opened the model")

    argv = ["--cwd", str(in_process), "--db", str(db)]
    assert module.main(argv, now_fn=lambda: _NOW, chat_session=never) == _common.EXIT_OK
    assert not (db.parent / "logs" / "outlook_summaries").exists()
