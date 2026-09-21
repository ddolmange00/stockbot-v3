"""provider 어댑터. 계약은 `base`, 구현은 시장별 하위 패키지(`kr`·`us`).

one-shot job 은 고른 provider 하나만 import 한다(`plan/impl/IMP-50-DATA.md` §17). 그래서 이
`__init__` 은 어떤 구현도 미리 끌어오지 않는다.
"""
