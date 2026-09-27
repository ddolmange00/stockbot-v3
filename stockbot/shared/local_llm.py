"""Shared local-LLM endpoint and default model configuration.

These constants live in the market-neutral kernel so KR and US application layers do not import
one another merely to share Ollama defaults.  Environment-specific model overrides remain owned by
their callers.
"""

from __future__ import annotations

# 2026-09-05 실측 교체(orca/control/ops/llm_bench 20260905-0556 · 3회 반복 재확인): gemma4:12b 가 사실
# 기반 한국어 JSON 해석·원장 집계에서 qwen2.5:14b(집계 0점·없는 ID 인용)를 앞서고 7.5GB 로 VRAM 에
# 온전히 적재된다. 이 PC 는 OLLAMA_MAX_LOADED_MODELS=1 이라 crypto·control·quant·쿠팡과 같은 모델을 쓴다.
#
# ⚠ gemma4 는 thinking 능력 모델이다(``/api/show`` capabilities 에 ``thinking``). 사고 길이는
# 프롬프트에 비례해 늘어난다 — 벤치의 짧은 프롬프트에서 ~300자였던 것이 실제 사실 시트(17KB)에서는
# 9,256자였다. Ollama 는 사고를 ``message.thinking`` 으로 분리하고 **``num_predict`` 예약을 사고와
# 본문이 함께 쓰므로**, 예약을 건 스키마 JSON 호출은 사고가 예약을 다 먹으면 ``content=""`` ·
# ``done_reason="length"`` 로 200 을 받는다(2026-09-07 장전 실사고: 장전 LLM 계획 10회 연속 실패).
# 따라서 **스키마 JSON 호출부는 요청에 ``"think": False`` 를 반드시 싣는다**(실측: 같은 프롬프트가
# 사고 3,000토큰 소진·본문 0 → 318토큰·정상 JSON, 98.8s → 22.2s). 판독은
# ``stockbot.analysis.llm_prompt_budget.decode_ollama_json_answer`` 하나로 통일한다.
DEFAULT_LOCAL_LLM_MODEL = "gemma4:12b"
DEFAULT_LOCAL_EMBEDDING_MODEL = "qwen3-embedding:0.6b"
OLLAMA_CHAT_URL = "http://localhost:11434/api/chat"
OLLAMA_EMBED_URL = "http://localhost:11434/api/embed"
# 2026-09-27 대표님 결정: 방향·어조 같은 **분류 라벨**은 Ollaya(보정 확률 분류기, ``ollaya serve``)가 맡는다
# — 생성은 위 Ollama 가 필요할 때만 적재·즉시 해제(``stockbot.analysis.llm_runtime``).
OLLAYA_DECIDE_URL = "http://127.0.0.1:11435/v1/systemone"
DEFAULT_CLASSIFIER_MODEL = "laya:multilingual"
# Keep every caller on one measured operating window.  Ollama reloads its ~10GB model server when
# ``num_ctx`` changes, so ordinary requests stay at 20,480.  Losslessly compacted full-company
# packets may step once to 22,528; native 32K was measured CPU-offloaded and about 3.6x slower.
DEFAULT_LOCAL_LLM_CONTEXT_TOKENS = 20_480

__all__ = [
    "DEFAULT_CLASSIFIER_MODEL",
    "DEFAULT_LOCAL_EMBEDDING_MODEL",
    "DEFAULT_LOCAL_LLM_CONTEXT_TOKENS",
    "DEFAULT_LOCAL_LLM_MODEL",
    "OLLAMA_CHAT_URL",
    "OLLAMA_EMBED_URL",
    "OLLAYA_DECIDE_URL",
]
