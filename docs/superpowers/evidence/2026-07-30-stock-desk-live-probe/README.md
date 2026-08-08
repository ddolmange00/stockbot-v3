# STOCK DESK 제한 실데이터 probe

2026-07-30 Task 11의 제한 실데이터 인수 근거다. 운영 `data/`·runner·launchd·주문 경로는 변경하지
않고, `env/trade.env`의 계좌 없는 `KIS_QUOTE_*` 분리 자격증명만 사용해 삼성전자 한 종목을 조회했다.

- capability: `ACCOUNTLESS_QUOTE_ONLY`
- HTTP: `GET inquire-price` 1회, `GET inquire-daily-itemchartprice` 1회
- account/balance/order call: 0회
- 정규화 결과: 현재가 208,500원, 일봉 100개
- identity: `bars_5d75685d0c7da3fda8ff1274`,
  `evidence_e451fb140bfa893760e9017c`, `analysis_f9e04c9b647177583b4bfb46`
- `price_as_of`는 KIS 응답을 수신해 snapshot을 만든 관측 시각이다.
- 후보 행은 `LIVE_PROBE_ONLY`로 표시한다. 실제 스캔 통과·선정점수·시나리오 존재를 뜻하지 않는다.

`receipt.json`이 redacted 기계 영수증, `surface_snapshot.json`이 격리 Desk 입력이다.
`discover-90x24.txt`, `analysis-price-90x24.txt`, `chart-90x24.txt`는 해당 입력에서 만든 실제 화면이다.

이 probe는 Research 데이터 경로의 실데이터 채택만 증명한다. 의도적으로 꺼 둔 상주 runner의 새 코드
채택, launch 설치본 수렴, watchdog/manifest 다음 사이클, 자동매매 운영 준비를 증명하지 않는다.
