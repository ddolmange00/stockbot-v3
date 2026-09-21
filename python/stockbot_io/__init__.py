"""stockbot_io — one-shot provider ingestion jobs (S8 E-4c).

`ARCHITECTURE.md`:56 의 "Python job (one-shot)" 가 이 패키지다:
``spawn → 필요한 provider 만 load → Arrow/Parquet 출력 → manifest → exit``.
장기 daemon 이 아니고, 판단 권한이 없으며(`plan/S8.md` §E: provider = raw → normalize →
Arrow → Parquet, 판단 0), `stockbot` 패키지를 **import 하지 않는다**
(`ARCHITECTURE.md`:57 thin adapter — httpx 수준의 의존만).

경계:

* 정규화 결과를 Parquet 으로 만드는 것은 Rust 다 — `stockcore.lake_commit_bars`
  (`rust/stock-py`)가 `stock-lake` 의 원자 커밋·CAS·manifest 를 그대로 쓴다. 이 패키지에
  pyarrow 의존은 없다.
* 계약(bars 14 열·`quality` 어휘·파티션 규칙)의 정본은 `rust/stock-domain` 이고, 여기서는
  그 계약에 맞는 dict 를 만들 뿐 계약을 다시 선언하지 않는다.
"""

from __future__ import annotations

#: 이 패키지의 판본. provider 판본(`ProviderAdapter.version`)과는 별개다.
__version__ = "0.1.0"

__all__ = ["__version__"]
