from __future__ import annotations

from trade.infra.public_figure_store import PublicFigureStore
from trade.observe.providers.public_figure_feed import fetch_public_figure_posts


def test_unverified_display_name_is_rejected() -> None:
    receipt = fetch_public_figure_posts(
        [{
            "person_id": "famous",
            "display_name": "Famous CEO",
            "verification": "DISPLAY_NAME_ONLY",
            "platform": "BLUESKY_PUBLIC",
            "url": "https://public.api.bsky.app/xrpc/app.bsky.feed.getAuthorFeed",
            "evidence_url": "https://example.test/evidence",
        }],
        since="2026-08-20T00:00:00Z",
        fetch_fn=lambda _url: "{}",
    )

    assert receipt.posts == ()
    assert receipt.errors[0].code == "UNVERIFIED_IDENTITY"


def test_rss_is_deduped_truncated_and_restart_safe(tmp_path) -> None:
    words = " ".join(f"word{i}" for i in range(40))
    xml = f"""<rss><channel><item><guid>release-1</guid>
      <title>Policy update</title><description>{words}</description>
      <pubDate>Thu, 20 Aug 2026 12:00:00 GMT</pubDate>
      <link>https://www.federalreserve.gov/newsevents/pressreleases/test.htm</link>
    </item></channel></rss>"""
    source = {
        "person_id": "FEDERAL_RESERVE_BOARD",
        "display_name": "Federal Reserve Board",
        "verification": "DOMAIN_OWNED",
        "platform": "RSS",
        "url": "https://www.federalreserve.gov/feeds/press_all.xml",
        "evidence_url": "https://www.federalreserve.gov/feeds/feeds.htm",
    }
    receipt = fetch_public_figure_posts(
        [source, source], since="2026-08-20T00:00:00Z", fetch_fn=lambda _url: xml,
        collected_at_utc="2026-08-21T00:00:00Z",
    )

    assert len(receipt.posts) == 1
    assert len(receipt.posts[0]["raw_excerpt"].split()) == 25
    assert receipt.posts[0]["interpretation"] is None  # immutable raw evidence; read seam explains it
    store = PublicFigureStore(tmp_path / "figures.sqlite3")
    store.capture(receipt.posts)
    store.capture(receipt.posts)
    observed_again = [dict(receipt.posts[0], collected_at_utc="2026-08-21T00:01:00Z")]
    store.capture(observed_again)
    assert PublicFigureStore(store.path).latest() == list(receipt.posts)


def test_cross_host_post_link_is_rejected_with_a_reason_code() -> None:
    xml = """<rss><channel><item><guid>x</guid><title>x</title>
      <pubDate>Thu, 20 Aug 2026 12:00:00 GMT</pubDate>
      <link>https://attacker.test/post</link></item></channel></rss>"""
    receipt = fetch_public_figure_posts(
        [{
            "person_id": "FED", "verification": "DOMAIN_OWNED", "platform": "RSS",
            "url": "https://www.federalreserve.gov/feed.xml",
            "evidence_url": "https://www.federalreserve.gov/evidence",
        }],
        since="2026-08-20T00:00:00Z", fetch_fn=lambda _url: xml,
    )
    assert receipt.posts == ()
    # 0 posts with 0 errors is indistinguishable from "no news"; the drop must be visible.
    assert [error.code for error in receipt.errors] == ["ITEM_HOST_MISMATCH"]
    assert "dropped=1" in (receipt.errors[0].detail or "")
    assert "attacker.test" in (receipt.errors[0].detail or "")


def test_feed_with_a_dtd_declaration_is_refused_before_parsing() -> None:
    xml = """<?xml version="1.0"?>
    <!DOCTYPE rss [<!ENTITY lol "lol">]>
    <rss><channel><item><guid>x</guid><title>&lol;</title>
      <pubDate>Thu, 20 Aug 2026 12:00:00 GMT</pubDate>
      <link>https://www.federalreserve.gov/post</link></item></channel></rss>"""
    receipt = fetch_public_figure_posts(
        [{
            "person_id": "FED", "verification": "DOMAIN_OWNED", "platform": "RSS",
            "url": "https://www.federalreserve.gov/feed.xml",
            "evidence_url": "https://www.federalreserve.gov/evidence",
        }],
        since="2026-08-20T00:00:00Z", fetch_fn=lambda _url: xml,
    )
    assert receipt.posts == ()
    assert [error.code for error in receipt.errors] == ["XML_DECLARATION_REJECTED"]
    assert "<!doctype" in (receipt.errors[0].detail or "")


def _stored_post(**overrides: object) -> dict[str, object]:
    base = {
        "post_id": "p1",
        "person_id": "FEDERAL_RESERVE_BOARD",
        "published_at_utc": "2026-08-20T12:00:00Z",
        "collected_at_utc": "2026-08-20T12:05:00Z",
        "source_url": "https://www.federalreserve.gov/a.htm",
        "raw_title": "Polciy update",
        "raw_excerpt": "body",
        "raw_sha256": "a" * 64,
        "mapped_symbols": [],
        "interpretation": None,
    }
    base.update(overrides)
    return base


def test_publisher_edit_isolates_that_row_instead_of_dropping_the_whole_poll(tmp_path) -> None:
    store = PublicFigureStore(tmp_path / "figures.sqlite3")
    original = _stored_post()
    store.capture([original])

    edited = _stored_post(
        raw_title="Policy update", raw_sha256="b" * 64,
        collected_at_utc="2026-08-20T12:15:00Z",
    )
    fresh = _stored_post(
        post_id="p2", raw_title="New release", raw_sha256="c" * 64,
        published_at_utc="2026-08-20T13:00:00Z", collected_at_utc="2026-08-20T12:15:00Z",
    )
    receipts = store.capture([edited, fresh])

    stored = {row["post_id"]: row for row in PublicFigureStore(store.path).latest()}
    # The edited row must not roll back the brand new post captured in the same poll.
    assert stored["p2"]["raw_title"] == "New release"
    # The captured original stays immutable; the edit is kept as a separate observation.
    assert stored["p1"]["raw_title"] == "Polciy update"
    assert [receipt["reason"] for receipt in receipts] == ["SOURCE_CONTENT_REVISED"]
    assert [row["raw_title"] for row in store.revisions("p1")] == ["Policy update"]
    # Re-observing the same edit on the next poll is idempotent, not a growing log.
    store.capture([edited])
    assert len(store.revisions("p1")) == 1


def test_latest_orders_by_real_time_across_mixed_utc_offsets(tmp_path) -> None:
    store = PublicFigureStore(tmp_path / "figures.sqlite3")
    store.capture([
        _stored_post(post_id="kst", published_at_utc="2026-08-20T09:00:00+09:00"),
        _stored_post(post_id="utc", published_at_utc="2026-08-20T02:00:00Z"),
    ])

    rows = PublicFigureStore(store.path).latest()
    # 09:00+09:00 is 00:00Z, i.e. two hours *before* 02:00Z; a raw string sort inverts it.
    assert [row["post_id"] for row in rows] == ["utc", "kst"]
    assert rows[1]["published_at_utc"] == "2026-08-20T09:00:00+09:00"


def test_fomc_minutes_are_explained_but_enforcement_is_low_relevance() -> None:
    from trade.observe.providers.public_figure_feed import interpret_public_figure_post

    minutes = interpret_public_figure_post({
        "person_id": "FEDERAL_RESERVE_BOARD",
        "raw_title": "Minutes of the Federal Open Market Committee, July 28-29, 2026",
    })
    enforcement = interpret_public_figure_post({
        "person_id": "FEDERAL_RESERVE_BOARD",
        "raw_title": "Federal Reserve Board issues enforcement action with Example Bank",
    })

    assert minutes["relevance"] == "HIGH"
    assert minutes["why_entity"] and minutes["market_relevance"] and minutes["watch_next"]
    assert minutes["title_ko"] and minutes["takeaway"] and minutes["transmission_path"]
    assert minutes["positive_case"] and minutes["risk_case"]
    assert enforcement["relevance"] == "LOW"


def test_individual_bank_application_is_not_misclassified_as_a_macro_fed_signal() -> None:
    from trade.observe.providers.public_figure_feed import interpret_public_figure_post

    approval = interpret_public_figure_post({
        "person_id": "FEDERAL_RESERVE_BOARD",
        "raw_title": (
            "Federal Reserve Board announces approval of application by "
            "National Westminster Bank Plc"
        ),
    })

    assert approval["category"] == "BANK_SUPERVISION_CASE"
    assert approval["relevance"] == "LOW"
    assert "거시 통화정책 신호가 아닙니다" in approval["why_selected"]
