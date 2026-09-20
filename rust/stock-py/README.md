# stock-py

`stock-domain` 의 계약(ABI 버전 · 계약 enum 17종 · contract_items · candidate identity 분해 · lake 파티션 ·
decision semantic fingerprint ·
strategy package 정규화/해시 · 틱 반올림(고정소수점 scale 상한 = `max_scale()`) · Arrow schema 4종)을
Python 모듈 `stockcore` 로 노출하는
PyO3(abi3-py312) cdylib 이며 `rust/` workspace 멤버다. 계산 의미의 정본은 Rust 쪽이고 이 crate 는
규칙을 다시 구현하지 않으며 `DomainError` 는 전부 `ValueError` 로 올린다(`ARCHITECTURE.md` §2-b ·
`STRATEGY.md` §3-5). Arrow `DataType` 은 계약 8종(`Utf8·Int64·Int32·UInt8·UInt32·UInt64·Float64·
Boolean`)으로만 명시 매핑하고 그 밖의 타입은 오류다.
빌드 = `cd rust/stock-py && <repo>/.venv/Scripts/python.exe -m maturin develop --release`(`.venv` 에
maturin 이 없으면 `VIRTUAL_ENV` 를 `.venv` 로 두고 PATH 의 `maturin develop --release`), 대조 =
`tests/unit/test_stockcore_conformance.py`. `stock-domain` 을 고친 뒤에는 `maturin develop` 을 다시
돌려야 conformance 결과가 최신 계약을 본다.
