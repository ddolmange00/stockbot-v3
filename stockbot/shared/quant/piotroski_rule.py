"""Piotroski F-Score 규칙 어휘(판본·9항목 이름) — 계산기와 리포트 계약이 같이 읽는 단일 정본.

계산은 ``stockbot.strategies.signals.fundamentals.piotroski`` 단독 소유다. 이 모듈은 그 계산기가
내는 항목 이름과 판본만 담는다 — 기반 계층 계약(``stockbot.shared.contracts.company_analysis``)이
코어 계층(``stockbot.strategies``)을 import 하지 않고 같은 어휘를 검증하게 하려는 위치다
(``tests/unit/test_layer_boundary.py``). 순수·외부의존 0.
"""
from __future__ import annotations

RULE_VERSION = "piotroski.v2.account_duration"
CRITERIA = ("ni_positive", "cfo_positive", "roa_increase", "cfo_gt_ni", "leverage_decrease",
            "current_ratio_increase", "no_new_issuance", "gross_margin_increase", "asset_turnover_increase")
