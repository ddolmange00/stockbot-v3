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


def test_cross_host_post_link_is_rejected() -> None:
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
