"""K1 purge of stored Naver search data past 21 days (`scripts/ops/k1_purge_files.py`) — synthetic tree.

Fixed contract (NAVER API terms search 2.4, source-terms addendum K1, owner approval 2026-10-18):

* an entry goes when its stored time (its own stamp, else its row/file stamp, else mtime) is before
  ``now - 21 days``; a younger one stays and is reported with its expiry — a later run removes it;
* per item: rows emptied with a reason / files deleted / lines filtered, everything else of a
  rewritten file kept (US rows, other keys, other log lines byte for byte);
* dry-run writes nothing (tree snapshot before == after); commit is idempotent;
* item 10 only when named, and refused while a desk writer runs (task state, heartbeat, job lock);
* the receipt names paths, counts and time ranges — no title, no URL.

Every title and URL below is synthetic.
"""
from __future__ import annotations

import hashlib
import importlib.util
import json
import os
import sqlite3
import sys
from datetime import UTC, datetime, timedelta
from pathlib import Path

import pytest

_REPO = Path(__file__).resolve().parents[2]
_SPEC = importlib.util.spec_from_file_location(
    "k1_purge_files_under_test", _REPO / "scripts" / "ops" / "k1_purge_files.py"
)
assert _SPEC is not None and _SPEC.loader is not None
k1 = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = k1  # dataclasses resolve the module by name
_SPEC.loader.exec_module(k1)

NOW = datetime(2026, 10, 18, 10, 0, tzinfo=UTC)
OLD = (NOW - timedelta(days=25)).isoformat()      # stored 2026-09-23: past the window
YOUNG = (NOW - timedelta(days=5)).isoformat()     # stored 2026-10-13: expires 2026-11-03
EDGE = (NOW - timedelta(days=21)).isoformat()     # exactly 21 days: still inside
KR_URL = "https://news.example.com/kr/{}"
US_URL = "https://finnhub.io/api/news?id={}"
STOPPED = {"STOCK Data desk_sections": "Disabled", "STOCK Data desk_collect": "ABSENT"}


def _write(path: Path, doc: object, *, indent: int | None = 2, crlf: bool = False) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(doc, ensure_ascii=False, indent=indent) + "\n"
    if crlf:
        text = text.replace("\n", "\r\n")
    path.write_bytes(text.encode("utf-8"))


def _read(path: Path) -> dict:
    return json.loads(path.read_bytes().decode("utf-8"))


def _age(path: Path, moment: datetime) -> None:
    os.utime(path, (moment.timestamp(), moment.timestamp()))


def _snapshot(*roots: Path) -> dict[str, tuple]:
    out = {}
    for root in roots:
        for dirpath, dirnames, filenames in os.walk(root):
            for name in dirnames:
                out[os.path.join(dirpath, name)] = ("dir",)
            for name in filenames:
                path = Path(dirpath) / name
                stat = path.stat()
                out[str(path)] = (stat.st_size, stat.st_mtime_ns,
                                  hashlib.sha256(path.read_bytes()).hexdigest())
    return out


def _news(i: int, *, kr: bool = True, published: str = OLD) -> dict:
    url = (KR_URL if kr else US_URL).format(i)
    return {"title": f"합성 제목 {i}", "url": url, "published_at": published,
            "source": "Naver News Search" if kr else "Finnhub"}


def build_tree(tmp_path: Path) -> tuple[Path, Path]:
    data, stock = tmp_path / "data", tmp_path / "stock"
    state, observe = data / "state", data / "observe"
    # 1 kr_market_news: stored OLD (one search)
    _write(state / "kr_market_news.json", {
        "schema": "kr_market_news.v1", "status": "OK", "generated_at_utc": OLD,
        "source": "Naver News Search API", "rows": [_news(1), _news(2)]})
    # 2 watchlist_news: KR old, KR young, US old
    _write(state / "watchlist_news.json", {
        "schema": "watchlist_news.v1", "generated_at_utc": YOUNG, "rows": [
            {"symbol": "005930", "market": "KR", "items": [_news(3)], "fetched_at_utc": OLD,
             "status": "ERROR", "error": "down"},
            {"symbol": "000660", "market": "KR", "items": [_news(4)], "fetched_at_utc": YOUNG,
             "status": "OK", "error": None},
            {"symbol": "AAPL", "market": "US", "items": [_news(5, kr=False)], "fetched_at_utc": OLD,
             "status": "OK", "error": None}]}, crlf=True)
    # 4 news_semantic: KR items old/young, US item, first_seen KR old/young/edge + US
    sem = observe / "semantic"
    items = {
        KR_URL.format(10): {"url": KR_URL.format(10), "market": "KR", "source_name": "naver_news_search",
                            "origin": ["COMPANY_ANALYSIS"], "first_seen_at_utc": OLD,
                            "published_at": OLD, "digest": {"summary": "합성 요약"}},
        KR_URL.format(11): {"url": KR_URL.format(11), "market": "KR", "source_name": "Naver News Search",
                            "origin": ["KR_MARKET_NEWS"], "first_seen_at_utc": YOUNG,
                            "published_at": YOUNG},
        US_URL.format(12): {"url": US_URL.format(12), "market": "US", "source_name": "Yahoo",
                            "origin": ["COMPANY_ANALYSIS"], "first_seen_at_utc": OLD,
                            "published_at": OLD},
    }
    first_seen = {KR_URL.format(10): OLD, KR_URL.format(11): YOUNG, US_URL.format(12): OLD,
                  "https://www.newsis-like.example/old": OLD, "https://kr2.example/edge": EDGE,
                  "https://www.cnbc.com/us-old": OLD}
    _write(sem / "news_semantic.json", {"schema": "news_semantic.v1", "generated_at_utc": YOUNG,
                                        "items": items, "first_seen": first_seen, "counts": {"articles": 3}})
    # 5 body cache
    bodies = sem / "cache" / "news"
    _write(bodies / "kr_old.json", {"schema": "semantic_news_body.v1", "url": KR_URL.format(10),
                                    "fetched_at_utc": OLD, "body_html": "<p>합성 본문</p>"})
    _write(bodies / "kr_young.json", {"schema": "semantic_news_body.v1", "url": KR_URL.format(11),
                                      "fetched_at_utc": YOUNG, "body_html": "<p>x</p>"})
    _write(bodies / "us_old.json", {"schema": "semantic_news_body.v1", "url": US_URL.format(12),
                                    "fetched_at_utc": OLD, "body_html": "<p>x</p>"})
    # 6 digests
    digests = sem / "cache" / "digests"
    tok = k1.news_token
    _write(digests / f"news_{tok(KR_URL.format(10))}.json", {"kind": "NEWS", "key": KR_URL.format(10),
                                                             "created_at_utc": OLD})
    _write(digests / f"direction_news_{tok(KR_URL.format(10))}.json", {"created_at_utc": OLD})
    _write(digests / f"direction_news_{tok('https://gone.example/x')}.json", {"created_at_utc": OLD})
    _write(digests / f"direction_news_{tok(US_URL.format(12))}.json", {"created_at_utc": OLD})
    _write(digests / f"direction_news_{tok(KR_URL.format(11))}.json", {"created_at_utc": YOUNG})
    _write(digests / "disclosure_abc.json", {"created_at_utc": OLD})
    # 7 snapshots (byte-identical pair)
    snap = {
        "schema_version": "surface_snapshot.v1", "generated_at_utc": YOUNG, "other": {"keep": [1, 2.5]},
        "company_analysis": {"items": [
            {"symbol": "005930", "market": "KR", "full": {"pit_cutoff": OLD, "news": [
                {**_news(20), "source": "naver_news_search"}]}},
            {"symbol": "000660", "market": "KR", "full": {"pit_cutoff": YOUNG, "news": [
                {**_news(21), "source": "naver_news_search"}]}},
            {"symbol": "NVDA", "market": "US", "full": {"pit_cutoff": OLD, "news": [
                {**_news(22, kr=False), "source": "Yahoo"}]}}]},
        "watchlist_news": {"generated_at_utc": YOUNG, "rows": [
            {"symbol": "005930", "market": "KR", "items": [_news(23)], "fetched_at_utc": OLD}]},
        "kr_market_news": {"generated_at_utc": YOUNG, "rows": [_news(24)]},
        "candidates": {"created_at_utc": OLD, "news_digest": [
            {"symbol": "005930", "title": "합성 제목 25", "url": KR_URL.format(25), "published_at": OLD}],
            "items": [{"symbol": "005930"}]},
        "interpretation": {"generated_at_utc": OLD, "market_thesis": "합성", "news_notes": [
            {"headline": "Synthetic"}], "kr_news_notes": [{"title": "합성 제목 26"}]},
    }
    _write(observe / "surface_snapshot.json", snap, indent=4, crlf=True)
    _write(observe / "surface_desk_snapshot.json", snap, indent=4, crlf=True)
    # 8 temp files
    (observe / "tmpold.tmp").write_bytes(b"x" * 100)
    _age(observe / "tmpold.tmp", NOW - timedelta(days=30))
    (observe / "tmpfresh.tmp").write_bytes(b"y" * 10)
    _age(observe / "tmpfresh.tmp", NOW - timedelta(minutes=10))
    # 9 candidates
    cand = {"schema_version": "candidates.v1", "created_at_utc": OLD, "candidates": [{"symbol": "005930"}],
            "provenance": {"run_id": "r1", "news_digest": [
                {"symbol": "005930", "title": "합성 제목 30", "url": KR_URL.format(30), "published_at": OLD}]}}
    _write(observe / "candidates" / "KR_CLOSE_2026-09-23.json", cand)
    _write(observe / "candidates" / "KR_CLOSE_2026-10-13.json", {**cand, "created_at_utc": YOUNG})
    # 11 session briefs
    briefs = state / "session_briefs" / "KR"
    _write(briefs / "2026-09-23" / "PRE" / "0001_sb_a.json", {
        "generated_at": OLD, "facts": [{"input": "kr_news", "source": "data/state/kr_market_news.json"}]})
    _write(briefs / "2026-09-23" / "CLOSE" / "0001_sb_b.json", {
        "generated_at": OLD, "facts": [{"input": "kr_index", "source": "lake"}]})
    _write(briefs / "2026-09-24" / "PRE" / "0001_sb_c.json", {
        "generated_at": OLD, "facts": [{"input": "kr_news", "source": "data/state/kr_market_news.json"}]})
    _write(briefs / "2026-10-13" / "PRE" / "0001_sb_d.json", {
        "generated_at": YOUNG, "facts": [{"input": "kr_news", "source": "data/state/kr_market_news.json"}]})
    # 12 interpretation brief
    _write(state / "interpretation_brief.json", {"generated_at_utc": OLD, "kr_news_notes": [{"title": "합성"}]})
    # 13 packets / advice
    _write(state / "company_decision_packets" / "KR_005930.json", {
        "analysis_lineage": {"pit_cutoff": OLD}, "news": [{"source": "naver_news_search"}]})
    _write(state / "company_decision_packets" / "KR_000660.json", {
        "analysis_lineage": {"pit_cutoff": OLD}, "news": []})
    _write(state / "company_decision_packets" / "US_AAPL.json", {
        "analysis_lineage": {"pit_cutoff": OLD}, "news": [{"source": "Finnhub"}]})
    _write(state / "company_research_advice" / "KR_005930.json", {
        "generated_at_utc": YOUNG, "fact_sheet": {"news": [{"source": "naver_news_search"}]}})
    # 14 worker log
    sample = ('{"ts": "%s", "level": "INFO", "msg": "naver_news relevance filter: X kept 1/2 '
              "enum_dropped=0 desc_kw={'k': 1} samples=['k|합성 제목|https://news.example.com/kr/40']\"}\n")
    plain = '{"ts": "%s", "level": "INFO", "msg": "naver_news relevance filter: X kept 1/2 samples=None"}\n'
    log = (sample % OLD + "other line one\r\n" + plain % OLD + sample % YOUNG + "last line").encode("utf-8")
    (observe / "stock_analysis_worker.log.1").write_bytes(log)
    # 15 deploy capture
    deploy = stock / "tmp" / "deploy-20261005"
    deploy.mkdir(parents=True)
    (deploy / "desk_sections_first.txt").write_bytes((sample % OLD + "exit=0\n").encode("utf-8"))
    (deploy / "untouched.txt").write_bytes(b"no samples here\n")
    # br broker report records
    _write(observe / "broker_reports" / "005930" / ("a" * 64 + ".json"), {
        "source_file": "005930_w4.kirs.or.kr_합성 제목.pdf", "registered_at": OLD,
        "source_url": "https://w4.kirs.or.kr/x.pdf", "discovery_source": "NAVER_SEARCH_WEBKR"})
    return data, stock


def _seed_desk(data: Path, *, heartbeat_at: str | None = None) -> Path:
    from stockbot.surface.desk_sections.store import DeskSectionStore

    db = data / "observe" / "desk_sections.sqlite"
    store = DeskSectionStore(db)
    store.publish(generated_at_utc="2026-10-03T03:48:04+00:00", surface_schema="surface_snapshot.v1",
                  sections={
                      "candidates": {"created_at_utc": OLD, "items": [], "news_digest": [
                          {"symbol": "005930", "title": "합성 제목 50", "url": KR_URL.format(50)}]},
                      "interpretation": {"generated_at_utc": OLD, "market_thesis": "합성",
                                         "kr_news_notes": [{"title": "합성 제목 51"}],
                                         "news_notes": [{"headline": "Synthetic"}]},
                      "positions": {"rows": [1]},
                  }, heartbeat=False)
    if heartbeat_at is not None:
        con = sqlite3.connect(db)
        con.execute("INSERT OR REPLACE INTO meta(key, value) VALUES ('generated_at_utc.rust', ?)",
                    (heartbeat_at,))
        con.commit()
        con.close()
    return db


def _run(data: Path, stock: Path, mode: str, *extra: str, states=STOPPED, wall: datetime = NOW) -> int:
    return k1.main(["--mode", mode, "--data-root", str(data), "--stock-root", str(stock),
                    "--now", NOW.isoformat(), *extra], task_states=lambda: dict(states), wall=wall)


def test_dry_run_writes_nothing_and_reports_every_item(tmp_path, capsys) -> None:
    data, stock = build_tree(tmp_path)
    _seed_desk(data)
    before = _snapshot(data, stock)
    code = _run(data, stock, "dry-run", "--only", ",".join(k1.ALL_ITEMS))
    assert code == 0
    assert _snapshot(data, stock) == before
    assert not (data / "state" / "k1_purge").exists()
    assert not (data / "state" / "data_jobs").exists()  # no lock file made
    out = capsys.readouterr().out
    assert "dry-run: nothing written" in out
    for item in k1.ALL_ITEMS:
        assert f"#{item} " in out
    assert "합성" not in out and "news.example.com" not in out


def test_commit_removes_only_entries_past_the_window(tmp_path) -> None:
    data, stock = build_tree(tmp_path)
    state, observe = data / "state", data / "observe"
    assert _run(data, stock, "commit") == 0

    market = _read(state / "kr_market_news.json")
    assert market["rows"] == [] and market["status"] == "EXPIRED"
    assert market["expired_rows"]["count"] == 2 and market["expired_rows"]["stored_at_utc"] == OLD

    raw = (state / "watchlist_news.json").read_bytes()
    assert b"\r\n" in raw  # the file's line ends kept
    rows = {row["symbol"]: row for row in json.loads(raw)["rows"]}
    assert rows["005930"]["items"] == [] and rows["005930"]["items_expired"]["count"] == 1
    assert rows["005930"]["status"] == "ERROR"
    assert len(rows["000660"]["items"]) == 1 and "items_expired" not in rows["000660"]
    assert len(rows["AAPL"]["items"]) == 1  # Finnhub: outside K1

    sem = _read(observe / "semantic" / "news_semantic.json")
    assert set(sem["items"]) == {KR_URL.format(11), US_URL.format(12)}
    assert set(sem["first_seen"]) == {KR_URL.format(11), US_URL.format(12), "https://kr2.example/edge",
                                      "https://www.cnbc.com/us-old"}
    assert sem["k1_purges"][0]["items_removed"] == 1 and sem["k1_purges"][0]["first_seen_removed"] == 2

    bodies = observe / "semantic" / "cache" / "news"
    assert sorted(p.name for p in bodies.iterdir()) == ["kr_young.json", "us_old.json"]
    digests = sorted(p.name for p in (observe / "semantic" / "cache" / "digests").iterdir())
    assert digests == sorted([f"direction_news_{k1.news_token(US_URL.format(12))}.json",
                              f"direction_news_{k1.news_token(KR_URL.format(11))}.json",
                              "disclosure_abc.json"])

    first = (observe / "surface_snapshot.json").read_bytes()
    assert first == (observe / "surface_desk_snapshot.json").read_bytes()
    assert b"\r\n" in first and first.startswith(b'{\r\n    "schema_version"')
    snap = json.loads(first)
    news = {item["symbol"]: item["full"]["news"] for item in snap["company_analysis"]["items"]}
    assert news["005930"] == [] and len(news["000660"]) == 1 and len(news["NVDA"]) == 1
    assert snap["watchlist_news"]["rows"][0]["items"] == []
    assert len(snap["kr_market_news"]["rows"]) == 1  # section stamped YOUNG
    assert "news_digest" not in snap["candidates"] and snap["candidates"]["news_digest_removed"]["count"] == 1
    assert snap["candidates"]["items"] == [{"symbol": "005930"}]
    assert snap["interpretation"]["kr_news_notes"] == [] and snap["interpretation"]["news_notes"] == []
    assert snap["interpretation"]["market_thesis"] == "합성" and snap["other"] == {"keep": [1, 2.5]}

    assert not (observe / "tmpold.tmp").exists() and (observe / "tmpfresh.tmp").exists()

    old_cand = _read(observe / "candidates" / "KR_CLOSE_2026-09-23.json")
    assert "news_digest" not in old_cand["provenance"]
    assert old_cand["provenance"]["news_digest_removed"]["count"] == 1
    assert old_cand["provenance"]["run_id"] == "r1" and old_cand["candidates"] == [{"symbol": "005930"}]
    assert "news_digest" in _read(observe / "candidates" / "KR_CLOSE_2026-10-13.json")["provenance"]

    briefs = state / "session_briefs" / "KR"
    left = sorted(p.relative_to(briefs).as_posix() for p in briefs.rglob("*.json"))
    assert left == ["2026-09-23/CLOSE/0001_sb_b.json", "2026-10-13/PRE/0001_sb_d.json"]
    assert not (briefs / "2026-09-23" / "PRE").exists() and not (briefs / "2026-09-24").exists()

    assert not (state / "interpretation_brief.json").exists()
    packets = sorted(p.name for p in (state / "company_decision_packets").iterdir())
    assert packets == ["KR_000660.json", "US_AAPL.json"]
    assert (state / "company_research_advice" / "KR_005930.json").exists()  # young

    log = (observe / "stock_analysis_worker.log.1").read_bytes().decode("utf-8")
    assert log.count("samples=['") == 1 and YOUNG in log  # the young sample line stays
    assert "other line one\r\n" in log and "samples=None" in log and log.endswith("last line")
    assert (stock / "tmp" / "deploy-20261005" / "desk_sections_first.txt").read_bytes() == b"exit=0\n"
    assert (stock / "tmp" / "deploy-20261005" / "untouched.txt").read_bytes() == b"no samples here\n"
    # broker records: held, unchanged
    record = next((observe / "broker_reports").rglob("*.json"))
    assert _read(record)["source_url"] == "https://w4.kirs.or.kr/x.pdf"


def test_commit_is_idempotent_and_a_later_run_takes_what_has_since_expired(tmp_path) -> None:
    data, stock = build_tree(tmp_path)
    assert _run(data, stock, "commit") == 0
    receipt_dir = data / "state" / "k1_purge"
    after_first = {k: v for k, v in _snapshot(data, stock).items() if "k1_purge" not in k}
    assert _run(data, stock, "commit") == 0
    after_second = {k: v for k, v in _snapshot(data, stock).items() if "k1_purge" not in k}
    assert after_second == after_first
    receipt = _read(receipt_dir / f"files-{NOW.date().isoformat()}.json")
    assert len(receipt["runs"]) == 2
    assert all(sum(r["entries_removed"] for r in run["reports"]) for run in receipt["runs"][:1])
    assert sum(r["entries_removed"] for r in receipt["runs"][1]["reports"]) == 0
    # 30 days later the young entries are past the window too.
    later = NOW + timedelta(days=30)
    code = k1.main(["--mode", "commit", "--data-root", str(data), "--stock-root", str(stock),
                    "--now", later.isoformat()], task_states=lambda: dict(STOPPED), wall=later)
    assert code == 0
    rows = {row["symbol"]: row for row in _read(data / "state" / "watchlist_news.json")["rows"]}
    assert rows["000660"]["items"] == []
    assert not (data / "state" / "session_briefs" / "KR" / "2026-10-13").exists()
    log = (data / "observe" / "stock_analysis_worker.log.1").read_bytes()
    assert b"samples=['" not in log


def test_receipt_names_paths_counts_and_ranges_never_titles_or_urls(tmp_path) -> None:
    data, stock = build_tree(tmp_path)
    assert _run(data, stock, "commit") == 0
    text = (data / "state" / "k1_purge" / f"files-{NOW.date().isoformat()}.json").read_text(encoding="utf-8")
    assert "합성 제목" not in text and "news.example.com" not in text and "finnhub.io" not in text
    run = json.loads(text)["runs"][0]
    by_item = {r["item"]: r for r in run["reports"]}
    assert run["cutoff_utc"] == (NOW - timedelta(days=21)).isoformat()
    assert by_item["4"]["stored_range_removed"] == [OLD, OLD]
    assert by_item["4"]["kept_expiry_range"][0] == (datetime.fromisoformat(EDGE) + timedelta(days=21)).isoformat()
    assert by_item["2"]["stored_basis_counts"] == {"row fetched_at_utc": 2}
    assert by_item["13"]["entries_removed"] == 1 and by_item["13"]["entries_kept"] == 1
    assert by_item["br"]["held"] == 1 and by_item["br"]["files_rewritten"] == 0
    assert by_item["8"]["files_deleted"] == 1


def test_item_10_runs_only_when_named_and_publishes_through_the_store(tmp_path) -> None:
    data, stock = build_tree(tmp_path)
    db = _seed_desk(data)
    raw_before = db.read_bytes()
    assert _run(data, stock, "commit") == 0
    assert db.read_bytes() == raw_before  # default set: item 10 untouched
    assert _run(data, stock, "commit", "--only", "10") == 0
    con = sqlite3.connect(db)
    sections = {name: (json.loads(payload), revision, origin)
                for name, payload, revision, origin in con.execute(
                    "SELECT name, payload, revision, origin FROM section")}
    meta = dict(con.execute("SELECT key, value FROM meta"))
    con.close()
    candidates, revision, origin = sections["candidates"]
    assert "news_digest" not in candidates and candidates["news_digest_removed"]["count"] == 1
    assert origin == "LEGACY_FROZEN" and revision == int(meta["revision"]) == 2
    interp = sections["interpretation"][0]
    assert interp["kr_news_notes"] == [] and interp["news_notes"] == []
    assert sections["positions"][1] == 1  # an untouched row keeps its revision
    assert "generated_at_utc" not in meta  # no heartbeat: the store does not look freshly produced
    # Idempotent: nothing left to publish.
    assert _run(data, stock, "commit", "--only", "10") == 0
    con = sqlite3.connect(db)
    assert dict(con.execute("SELECT key, value FROM meta"))["revision"] == "2"
    con.close()


@pytest.mark.parametrize("states, heartbeat", [
    ({"STOCK Data desk_sections": "Ready", "STOCK Data desk_collect": "Disabled"}, None),
    ({"STOCK Data desk_sections": "Disabled", "STOCK Data desk_collect": "Running"}, None),
    (STOPPED, (NOW - timedelta(minutes=3)).isoformat()),
])
def test_item_10_refuses_while_a_desk_writer_runs(tmp_path, states, heartbeat) -> None:
    data, stock = build_tree(tmp_path)
    db = _seed_desk(data, heartbeat_at=heartbeat)
    raw_before = db.read_bytes()
    assert _run(data, stock, "commit", "--only", "10", states=states) == k1.EXIT_REFUSED
    assert db.read_bytes() == raw_before
    run = _read(data / "state" / "k1_purge" / f"files-{NOW.date().isoformat()}.json")["runs"][0]
    report = run["reports"][0]
    assert report["status"] == "REFUSED" and report["entries_removed"] == 0 and report["error"]


def test_item_10_refuses_when_the_task_state_cannot_be_read(tmp_path) -> None:
    data, stock = build_tree(tmp_path)
    db = _seed_desk(data)
    raw_before = db.read_bytes()

    def broken() -> dict[str, str]:
        raise k1.TaskProbeError("no powershell")

    code = k1.main(["--mode", "commit", "--only", "10", "--data-root", str(data), "--stock-root",
                    str(stock), "--now", NOW.isoformat()], task_states=broken, wall=NOW)
    assert code == k1.EXIT_REFUSED and db.read_bytes() == raw_before


def test_item_10_refuses_while_the_job_lock_is_held(tmp_path, monkeypatch) -> None:
    from stockbot.shared.utils import file_lock

    data, stock = build_tree(tmp_path)
    db = _seed_desk(data)
    raw_before = db.read_bytes()
    monkeypatch.setattr(file_lock, "try_lock_exclusive", lambda _handle, nonblocking=False: False)
    assert _run(data, stock, "commit", "--only", "10") == k1.EXIT_REFUSED
    assert db.read_bytes() == raw_before


def test_a_failed_replace_leaves_the_original(tmp_path, monkeypatch) -> None:
    data, stock = build_tree(tmp_path)
    path = data / "state" / "watchlist_news.json"
    before = path.read_bytes()

    def refuse(_src, _dst):
        raise PermissionError("held by another process")

    monkeypatch.setattr(k1.os, "replace", refuse)
    monkeypatch.setattr(k1.time, "sleep", lambda _s: None)
    assert _run(data, stock, "commit", "--only", "2") == k1.EXIT_FAILED
    assert path.read_bytes() == before
    assert not [p for p in path.parent.iterdir() if p.name.endswith(".part")]


def test_unknown_item_and_naive_now_are_usage_errors(tmp_path) -> None:
    data, _stock = build_tree(tmp_path)
    assert k1.main(["--mode", "dry-run", "--only", "3", "--data-root", str(data)]) == k1.EXIT_USAGE
    assert k1.main(["--mode", "dry-run", "--now", "2026-10-18T10:00:00", "--data-root", str(data)]) == k1.EXIT_USAGE
