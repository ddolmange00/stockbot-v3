"""지도(atlas) 페이지 '판단 방법론' 절의 계약 락.

이 절의 규율은 하나다 — **수치는 화면이 소유하지 않는다**. 모든 숫자는
``GET /api/desk/methodology``(``desk_methodology.v1``) 계약값을 ``data-mv`` 슬롯에 변환 없이
주입하고, 계약 실패·키 결측은 조용한 폴백이 아니라 슬롯 ``—`` + 상단 배너로 표면화한다
(§3-O② silent fallback 금지). 테스트는 그 규율이 코드에 남아 있는지를 잠근다.
"""

import re
import tempfile
from pathlib import Path


def _tmp() -> Path:
    return Path(tempfile.mkdtemp(prefix="atlas_method_"))

_HTML = (
    Path(__file__).resolve().parents[2] / "stockbot" / "surface" / "dashboard" / "templates" / "atlas.html"
).read_text(encoding="utf-8")

_SCRIPT = _HTML[_HTML.index("<script>") : _HTML.rindex("</script>")]

# 방법론 절만 잘라낸다 — 기존 섹션의 문자열에 걸려 통과·실패가 둘 다 거짓이 되는 것을 막는다.
_METHOD = _HTML[_HTML.index('<h2 id="method"') : _HTML.index('<h2 id="data"')]

_SECTIONS = (
    "method",
    "scan",
    "playbooks",
    "grade",
    "scoring",
    "selection",
    "lifecycle",
    "sources",
)


def _fn(name: str) -> str:
    """atlas.html 인라인 JS 의 최상위 ``function <name>(`` 한 개 본문."""
    start = _SCRIPT.index(f"\nfunction {name}(")
    nxt = _SCRIPT.find("\nfunction ", start + 1)
    return _SCRIPT[start:] if nxt < 0 else _SCRIPT[start:nxt]


def test_methodology_sections_and_toc_entries_exist() -> None:
    """앵커가 없으면 TOC 링크는 조용히 죽는다(스크롤 하이라이트도 첫 항목에 고정된다)."""
    assert '<div class="group">판단 방법론</div>' in _HTML
    for anchor in _SECTIONS:
        assert f'<h2 id="{anchor}"' in _HTML, f"{anchor} 섹션 heading 이 없다"
        assert f'<a href="#{anchor}">' in _HTML, f"{anchor} TOC 링크가 없다"
    # TOC 링크는 전부 실재 앵커를 가리킨다(끊긴 링크 0).
    ids = set(re.findall(r'<h2 id="([a-z_]+)"', _HTML))
    for href in re.findall(r'<a href="#([a-z_]+)">', _HTML):
        assert href in ids, f"TOC 링크 #{href} 의 대상 heading 이 없다"


def test_every_number_slot_is_contract_fed_and_defaults_to_a_dash() -> None:
    """슬롯 기본값이 ``—`` 여야 JS 실패·no-JS 에서도 거짓 수치가 뜨지 않는다."""
    slots = re.findall(r'<span class="mv"[^>]*data-mv="([^"]+)"[^>]*>([^<]*)</span>', _METHOD)
    assert len(slots) >= 60, f"방법론 절의 수치 슬롯이 {len(slots)}개뿐이다"
    for path, default in slots:
        assert default == "—", f"{path} 슬롯의 기본값이 '{default}' 다 (— 여야 한다)"
        assert path.split(".")[0] in {
            "kr_scan", "kr_entry", "kr_screen", "external_context", "selection",
            "manage_ladder", "us_scan", "us_screen", "horizon_scoring",
        }, f"{path} 가 desk_methodology.v1 계약 그룹 밖이다"


def test_methodology_prose_carries_no_hardcoded_thresholds() -> None:
    """서술 본문에 임계·가중 숫자가 박히면 계약과 화면이 이원화된다.

    허용되는 숫자는 구조적 리터럴(SVG 좌표·CSS·aria)뿐이므로 태그를 걷어낸 **표시 텍스트**만 본다.
    """
    text = re.sub(r"<[^>]+>", " ", _METHOD)
    text = text.replace("—", " ")
    # 백분율·배수·R 배수·일수 같은 판단 임계가 본문에 직접 적히면 실패.
    for pattern in (r"\d+(\.\d+)?\s*%", r"\d+(\.\d+)?\s*배", r"\d+(\.\d+)?\s*R\b"):
        found = re.search(pattern, text)
        assert found is None, f"방법론 서술에 하드코딩 수치가 있다: {found.group(0)!r}"
    # 연구 인용 연도는 수치가 아니라 출처 식별자이므로 예외적으로 허용된다.
    assert "Jang 2017" in _METHOD and "Zarattini" in _METHOD


def test_contract_loader_reads_the_versioned_schema_and_never_transforms_values() -> None:
    load = _fn("methodologyLoad")
    assert "fetch('/api/desk/methodology')" in load
    assert "desk_methodology.v1" in load, "스키마 버전을 확인하지 않는다"
    assert "if (!r.ok) throw new Error" in load, "non-200 을 성공으로 읽는다"

    text = _fn("methodologyText")
    # 표기는 포맷터 SSOT 한 곳에서만 한다 — 렌더러가 직접 반올림·곱셈을 하면 표기가 갈린다.
    for forbidden in ("toFixed(", "* 100", "Math.round", "toLocaleString", "replace("):
        assert forbidden not in text, f"슬롯 렌더러가 포맷터 밖에서 값을 만진다: {forbidden}"
    assert "mvFormat(v, kind)" in text, "선언된 포맷 종류를 포맷터에 넘기지 않는다"
    assert "String(v)" in text, "포맷 미선언 슬롯이 raw 로 떨어지지 않는다"
    # 객체를 슬롯에 문자열화(“[object Object]”)하지 않고 미해결로 센다.
    assert "return null; /* 객체" in text


def test_display_formatting_is_declared_per_slot_and_lives_in_one_formatter() -> None:
    """포맷은 슬롯이 **선언**하고 변환은 한 함수만 한다 — 암묵 변환·중복 포맷터 금지."""
    kinds = set(re.findall(r'data-mv-fmt="([^"]+)"', _METHOD))
    assert kinds <= {"krw", "pct", "ratio", "int"}, f"미정의 포맷 종류: {kinds}"
    assert kinds == {"krw", "pct", "ratio", "int"}, "선언된 포맷 종류가 실제로 안 쓰인다"

    # data-mv-fmt 는 항상 data-mv 와 한 몸이다(포맷만 선언되고 값이 없는 슬롯 금지).
    for tag in re.findall(r"<span[^>]*data-mv-fmt=[^>]*>", _METHOD):
        assert "data-mv=" in tag, f"값 없는 포맷 선언: {tag}"

    fmt = _fn("mvFormat")
    # 값 재계산·기호 날조 금지 — 허용된 스케일 변환은 백분율(×100)과 억/조뿐이다.
    assert "value * 100" in fmt and "1e8" in fmt and "1e12" in fmt
    for forbidden in ("Math.log", "Math.pow", "Math.sqrt", "/ 0"):
        assert forbidden not in fmt, f"포맷터가 값을 재계산한다: {forbidden}"
    # 선언 없는 값은 절대 포맷하지 않는다(암묵 변환 차단).
    assert "|| !kind) return null" in fmt


def test_display_string_values_are_never_given_an_arithmetic_format() -> None:
    """계약이 문자열로 낸 값(예: 눌림 단 구간 ``"8~15"``)에 산술 포맷을 걸면 표기가 깨진다.

    생산자가 범위를 **표시 문자열**로 내는 자리는 숫자가 아니므로 krw/pct/ratio/int 어느 것도
    적용 대상이 아니다 — 포맷은 선언식이라 잘못 선언해도 조용히 raw 로 떨어지지만, 그 조용함이
    다음 사람에게 "여긴 포맷 가능"이라는 오해를 남긴다.
    """
    from stockbot.analysis.desk_methodology import build_desk_methodology

    payload = build_desk_methodology()
    produced = dict(_leaves_with_values(payload))

    for tag in re.findall(r"<span[^>]*data-mv=[^>]*>", _METHOD):
        path = re.search(r'data-mv="([^"]+)"', tag).group(1)
        kind = re.search(r'data-mv-fmt="([^"]+)"', tag)
        if kind is None:
            continue
        value = produced.get(path)
        # 리스트는 원소별로 포맷된다(예: top_n.live_defaults=[60]) — 원소 전부가 수치여야 한다.
        items = value if isinstance(value, list) else [value]
        assert items and all(
            isinstance(v, (int, float)) and not isinstance(v, bool) for v in items
        ), f"{path} 는 {type(value).__name__} 인데 산술 포맷 '{kind.group(1)}' 이 선언됐다"

    # 대표 사례 회귀 락 — 이 세 키는 표시 문자열이라 영구히 포맷 대상이 아니다.
    for tier in ("tier1_range_pct", "tier2_range_pct", "tier3_range_pct"):
        path = f"kr_scan.playbooks.momentum_pullback.{tier}"
        assert isinstance(produced[path], str), f"{tier} 가 더는 표시 문자열이 아니다"
        tag = re.search(rf'<span[^>]*data-mv="{re.escape(path)}"[^>]*>', _METHOD)
        assert tag is not None, f"{path} 슬롯이 없다"
        assert "data-mv-fmt" not in tag.group(0), f"{tier} 문자열에 산술 포맷이 걸렸다"


def _leaves_with_values(node, prefix=""):
    if isinstance(node, dict):
        for key, value in node.items():
            yield from _leaves_with_values(value, f"{prefix}.{key}" if prefix else key)
    else:
        yield prefix, node


def test_formatted_slots_keep_the_contract_raw_value_one_hover_away() -> None:
    """표기를 예쁘게 한 순간 원값이 사라지면 '계약값 그대로'라는 약속이 깨진다."""
    title = _fn("mvTitle")
    assert "JSON.stringify(raw)" in title
    assert "path + ' = '" in title
    assert "계약에 키 없음" in title, "키 부재와 값을 구분하지 않는다"

    apply_fn = _fn("methodologyApply")
    assert "el.title = mvTitle(path, raw)" in apply_fn
    # 원값 title 은 포맷 여부와 무관하게 **모든** 슬롯에 붙는다(포맷 분기 이전에 설정).
    assert apply_fn.index("el.title = mvTitle") < apply_fn.index("data-mv-fmt")


def test_missing_keys_are_counted_and_surfaced_not_silently_blanked() -> None:
    """키 결측을 그냥 ``—`` 로 두고 끝내면 계약 드리프트가 영원히 안 보인다."""
    apply_fn = _fn("methodologyApply")
    assert "missing.push(path)" in apply_fn
    assert "el.classList.add('miss')" in apply_fn
    assert "return missing;" in apply_fn
    # 슬롯이 자기 계약 키와 원값을 스스로 밝힌다(추적 가능성).
    assert "el.title = mvTitle(path, raw)" in apply_fn

    load = _fn("methodologyLoad")
    assert "수치 계약 부분 결손" in load
    assert "missing.length" in load
    # 전건 해결일 때만 배너를 끈다.
    assert "methodologyBanner('', [])" in load


def test_contract_failure_shows_the_honest_top_banner_and_dashes_every_slot() -> None:
    fail = _fn("methodologyFail")
    assert "수치 계약 로드 실패" in fail
    assert "서술만 유효" in fail
    assert "el.textContent = '—'" in fail
    assert "el.classList.add('miss')" in fail
    # 사유를 삼키지 않고 배너에 싣는다.
    assert "reason" in fail
    assert 'id="mvBanner"' in _HTML and 'id="mvBannerText"' in _HTML
    assert 'id="mvBannerPaths"' in _HTML
    assert '.m-banner{display:none' in _HTML, "배너 기본 상태가 노출이면 평시에 거짓 경고가 뜬다"
    assert _HTML.index('id="mvBanner"') < _HTML.index('<h2 id="overview"'), "배너가 페이지 상단이 아니다"


def test_every_figure_is_an_accessible_labelled_image() -> None:
    figures = re.findall(r"<svg\b[^>]*>", _METHOD)
    assert len(figures) == 8, f"도해가 {len(figures)}개다 (8개여야 한다)"
    for tag in figures:
        assert 'role="img"' in tag, f"SVG 에 role 이 없다: {tag[:80]}"
        label = re.search(r'aria-label="([^"]+)"', tag)
        assert label is not None, f"SVG 에 aria-label 이 없다: {tag[:80]}"
        assert len(label.group(1)) >= 20, "aria-label 이 그림 내용을 말하지 않는다"
        assert "viewBox=" in tag, "viewBox 없는 SVG 는 반응형이 아니다"
        assert "width=" not in tag and "height=" not in tag, "고정 크기 SVG 는 좁은 화면에서 잘린다"
    # 모든 도해에 캡션이 붙는다(그림 밖 해석 = 그림 안에는 데이터 이름만).
    assert _METHOD.count('class="figcap"') == 8


def test_figures_use_theme_tokens_so_light_mode_stays_legible() -> None:
    """SVG 안에 색 리터럴을 박으면 라이트 테마에서 안 보인다(전 색 = var(--*))."""
    svgs = re.findall(r"<svg\b.*?</svg>", _METHOD, re.S)
    assert svgs, "방법론 절에 SVG 가 없다"
    for svg in svgs:
        for literal in ("#fff", "#000", "white", "black", 'stroke="#', 'fill="#', "rgb("):
            assert literal not in svg, f"도해에 색 리터럴 {literal!r} 이 있다"
        # 색은 전부 클래스로만 — 인라인 paint 속성이 있으면 테마 토큰을 우회한다.
        for attr in ('fill="', 'stroke="'):
            assert attr not in svg, f"도해가 인라인 {attr} 로 색을 지정한다"
    # 도해 전용 클래스는 전부 토큰 색을 쓴다.
    for rule in (".fg-path{", ".fg-t{", ".fg-tk{", ".fg-box{", ".fg-conn{"):
        start = _HTML.index(rule)
        body = _HTML[start : _HTML.index("}", start)]
        for prop in ("fill:", "stroke:"):
            for chunk in body.split(";"):
                if chunk.strip().startswith(prop):
                    value = chunk.split(":", 1)[1].strip()
                    assert value == "none" or value.startswith("var(--"), (
                        f"{rule} 의 {prop} 가 토큰이 아니다: {value}"
                    )


def test_new_content_avoids_the_retired_left_strip_callout() -> None:
    """기존 .callout(좌측 색 스트립)은 구 콘텐츠 전용 — 새 절은 full-border 카드만 쓴다."""
    assert 'class="callout"' not in _METHOD
    assert ".mnote{border:1px solid var(--border)" in _HTML


def test_three_badge_kinds_separate_prior_from_measured_from_convention() -> None:
    """수치의 성격(문헌 prior · 실측 · 표시 관례)을 구분하지 않으면 미측정값이 사실처럼 읽힌다."""
    for cls in ("chip prior", "chip meas", "chip conv"):
        assert cls in _METHOD, f"{cls} 배지가 방법론 절에 없다"
    for rule in (".chip.prior{", ".chip.meas{", ".chip.conv{"):
        assert rule in _HTML


def test_the_two_letter_grade_systems_are_explicitly_separated() -> None:
    """Conviction 등급(사이즈)과 지평 점수 등급(연구)을 섞어 읽으면 오독이 확정된다."""
    assert "레터 등급(A·B·C)은 이 시스템에 두 곳뿐이고" in _METHOD
    assert "사이즈 다이얼" in _METHOD or "사이즈 배수" in _METHOD
    assert "지평 A · Conviction C" in _METHOD


def test_scoring_section_keeps_its_honesty_disclosures() -> None:
    """정직 문장이 빠지면 이 절은 '점수 높으니 사라' 로 읽힌다."""
    for disclosure in (
        "이 점수는 어떤 매매 경로에도 주입되지 않는다",
        "B/P ≡ E/P ÷ ROE",
        "설계가 말하는 가중과 실효 노출이 다르다",
        "실행 가능한 최초가",
        "랭킹에 family 점수는 쓰이지 않는다",
        "백분위 등수이지 기대수익률이 아니고",
        "관측 전용",
        "수축 전용",
    ):
        assert disclosure in _METHOD, f"정직 서술 누락: {disclosure}"
    # 지평 점수 권한은 화면이 자기 말로 쓰지 않고 계약값을 읽는다.
    assert 'data-mv="horizon_scoring.authority"' in _METHOD
    assert 'data-mv="external_context.authority"' in _METHOD
    assert 'data-mv="selection.composition.authority"' in _METHOD


def test_prose_columns_are_width_limited_for_readability() -> None:
    assert ".prose{max-width:74ch}" in _HTML
    assert 'class="sub prose"' in _METHOD


def _leaves(node, prefix=""):
    if isinstance(node, dict):
        for key, value in node.items():
            yield from _leaves(value, f"{prefix}.{key}" if prefix else key)
    else:
        yield prefix


def test_every_slot_resolves_against_the_real_methodology_producer() -> None:
    """생산자↔소비자 파리티 — 화면이 읽는 키가 실제로 생산되는지 실 payload 로 대조한다.

    슬롯 기본값이 ``—`` 라서 키가 하나 사라져도 화면은 조용히 정상으로 보인다. 그 조용한 실패를
    막는 유일한 지점이 이 테스트다(§3-O ①② 생산자→소비자 전수 배선 + silent fallback 금지).
    계약이 키를 개명하면 여기가 red 가 되고, 그때 해설도 같이 고친다.
    """
    from fastapi.testclient import TestClient

    from stockbot.surface.dashboard.app import create_app

    # 함수 직호출이 아니라 **실제 라우트 응답**으로 대조한다 — 직렬화·라우트 배선까지가 소비 경로다.
    with TestClient(create_app(_tmp() / "state", _tmp() / "log")) as client:
        response = client.get("/api/desk/methodology")
    assert response.status_code == 200, f"방법론 계약 라우트가 {response.status_code}"
    payload = response.json()
    assert payload["schema"] == "desk_methodology.v1"

    produced = set(_leaves(payload))
    slots = sorted(set(re.findall(r'data-mv="([^"]+)"', _METHOD)))
    assert slots, "방법론 절에 수치 슬롯이 없다"
    unresolved = [s for s in slots if s not in produced]
    assert not unresolved, (
        f"{len(unresolved)}개 슬롯이 계약에 없다 — 화면에 영구 '—' 와 정직 배너가 뜬다: {unresolved}"
    )


def test_explicit_null_in_the_contract_is_not_counted_as_a_missing_key() -> None:
    """``score_cut: null`` 은 "컷이 없다"는 **사실**이지 계약 결손이 아니다.

    둘을 같은 ``—`` 로 뭉치면 정상 계약에서도 배너가 결손을 외쳐 거짓 경보가 상시화된다.
    """
    from stockbot.analysis.desk_methodology import build_desk_methodology

    assert build_desk_methodology()["selection"]["watchlist"]["score_cut"] is None
    assert 'data-mv="selection.watchlist.score_cut"' in _METHOD

    apply_fn = _fn("methodologyApply")
    assert "raw === null" in apply_fn, "값 null 과 키 부재를 구분하지 않는다"
    assert "'없음'" in apply_fn
    assert "MV_ABSENT" in apply_fn
    path_fn = _fn("methodologyPath")
    assert path_fn.count("return MV_ABSENT") == 2, "키 부재 경로가 sentinel 을 반환하지 않는다"
