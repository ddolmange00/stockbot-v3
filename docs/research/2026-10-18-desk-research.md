# 데스크 화면 설계 — 벤더 1차 근거 조사 (2026-10-18)

범위: 토스증권 PC, 키움 영웅문4, TradingView, IBKR TWS, Webull, Moomoo, Finviz, StockCharts RRG, Tradervue/TraderSync, Koyfin, Bloomberg(참고).
표기: **[문서]** = 벤더 도움말·매뉴얼·제품 페이지 원문. **[실관측]** = 벤더 공개 페이지를 비로그인 상태로 렌더링해 본 UI 문자열(2026-10-18). **미확인** = 1차 출처에서 확인 못 함(추정으로 메우지 않음).
로그인·자격증명 입력 없음. 모든 인용은 짧은 원문 또는 의역.

---

## 1. 주문 창

### 토스증권 PC [실관측, 비로그인]
URL: https://www.tossinvest.com/stocks/A000660/order , https://www.tossinvest.com/stocks/US19990310001/order
- 화면 구성: 종목 헤더(현재가, 전일 대비, "1일 범위 / 52주 범위", "거래대금 1위", "체결강도 102%", "외국인 순매수/순매도 순위", "기관 순매수/순매도 순위", "시가총액 순위") → 탭 "차트 · 호가 / 종목정보 / 뉴스 · 공시 / 거래현황 / 커뮤니티".
- "패널 편집": 차트·호가·시세·일반주문·개인·외국인·기관·커뮤니티 패널을 드래그로 재배치 ("To pick up a draggable item, press the space bar…").
- 일반주문 패널(KR): "주문 유형 / 지정가 / 시장가 / 가격 [가격 내리기][가격 올리기] / 수량 [수량 1주 빼기][수량 1주 더하기] / 10% 25% 50% 최대 / 총 주문 금액 / 주문 가능 금액".
- 일반주문 패널(US): 위에 더해 "주문 방법: 수량 / 소수점" 선택.
- 호가 패널 내용: "호가를 보려면 로그인이 필요해요" → **미확인**(로그인 필요).
- 시세 패널: 실시간/일별 체결 리스트(체결가·체결량·등락률·거래량·시간).
- 하단 상시 띠: "달러 인덱스, 달러 환율, 나스닥, S&P 500, 필라델피아 반도체, VIX" (매크로 미니 테이프).
- 오른쪽 사이드: "내 투자 / 관심 / 최근 본 / 실시간 / 토스증권 AI"(AI가 종목별 등락 사유 한 줄 요약, 예 "엔비디아 AI·반도체 약세로 0.2% 하락").
- 가격 기본값(현재가/최우선호가), 손절 시 예상손실 표시, OCO/브래킷: **미확인**(로그인 뒤 동작).

### 키움 영웅문4 [문서]
- [4989] 키움주문 — https://download.kiwoom.com/hero4_help_new/4989.htm
  - 구성: "호가창, 주문창, 차트창, 계좌정보창 등 총 4개의 화면". 호가창은 10단계, "각 호가별 주문잔량을 수치뿐만 아니라 배경의 막대그래프로 표시".
  - 수량: "[예수금] 앞에 v 표시를 하면 잔고의 예수금만큼 수량이 자동으로 입력됩니다.(원하는 %로 조절하실 수 있습니다.) 직접 입력하실 경우 체크는 해제". 매도: "자동(잔고 100%)… 잔고 비율은 설정에서 변경". 정정/취소: "자동(미체결 100%)" 또는 "잔량전부".
  - 가격: "자동(현재가)… 자동으로 입력되는 가격을 설정에서 저장할 수 있습니다", "시장가 앞에 v 표시 → 가격 입력 안 함".
  - 호가 우클릭 → [8949] 주식미니주문, "커서를 위치시킨 호가창의 가격이 주문가격으로 자동 입력". "±N호가로 설정 시 주문시점 호가가 존재하지 않으면 주문가격이 상/하한가로 설정"(NXT 프리마켓 직전 예).
  - 호가 마우스오버 → 해당 호가의 전일대비 등락률 툴팁.
- [0302] 키움주문(5단) — https://download.kiwoom.com/hero4_help_new/0302.htm
  - 계좌정보창 탭: 미체결/잔고/예수금/당일매매/주문가능/잔고확인/체결확인/차트/원장미체결/주문가능추정. 체크박스로 "[일괄정정] [일괄취소] [일괄매도]".
  - 잔고 계산식 명시: "실현손익 = (매도체결가 − 매입가) × 매도체결량 − 수수료 − 세금", "추정자산액 = D+2 예수금 + 평가금액 합계 − 현재가 매도 시 수수료·세금", "수수료는… HTS 수수료율(0.015%) 적용". "보유잔고 200종목 이상… 실시간 처리 지연".
  - 안전: "모든 주문화면은 엔터키로 주문 가능… 종합환경설정 > 주문설정 '주문버튼 Enter/Space키 주문 사용 안함'".
- [0311] 주식Stop주문 — https://download.kiwoom.com/hero4_help_new/0311.htm
  - Stop(진입)·StopLoss(청산) 감시 주문. 감시조건 = 비교가격(현재가/매도호가) vs 기준가격, 연산자 `<, <=, =, >=, >`. 주문설정 = 주문처리방식(수동/자동)·종류·가격·수량을 미리 저장.
  - "종목감시가 시작되었다면 해당 화면을 종료하더라도 시세감시 및 자동주문이 실행… 다만 HTS를 종료하면 더 이상 실행되지 않음"(클라이언트 상주 감시). "상(하)한가처럼 호가가 없으면 비교가격 자체가 없어 포착 안 됨".
- [0400] 주식셀앤바이주문 — 매도 체결 뒤 미리 설정한 매수 자동 실행. 호가창 연결버튼 [투]→[0780], [거]→[0126] 미니거래원.

### TradingView [문서]
- 소비자 도움말: 브래킷 = "attach take-profit and stop-loss… When one of the linked orders is executed, the other is automatically canceled" — https://www.tradingview.com/support/solutions/43000754951-order-brackets/
- 포지션 브래킷 = "stop-loss and take-profit levels that apply to the entire open position, not individual orders… even when trading with multiple entries or partial fills" — https://www.tradingview.com/support/solutions/43000754954-position-brackets/
- Brackets Management: 포지션 청산·반전 시 브래킷 자동 취소, 포지션 수량 변경 시 자동 수정, 새 브래킷 체결 시 옛 브래킷 취소·수량 재조정. 여러 SL/TP 쌍이 있으면 1쌍만 남을 때까지 관리 꺼짐. 보정은 "price is at least 10 ticks away from all orders"일 때만, 변경은 알림으로 통지 — https://www.tradingview.com/support/solutions/43000631987-how-does-brackets-management-work/
- 아래는 **브로커 연동용 Charting Library 문서**(소비자 도움말 아님) — https://www.tradingview.com/charting-library-docs/latest/trading_terminal/order-ticket/
  - Order Ticket(= Order Panel) 진입: Account Manager의 Trade 버튼, 가격축 Plus, 레전드의 Buy/Sell Market, 차트 우클릭.
  - 주문유형 기본 market/limit/stop, stop-limit은 옵션.
  - 생략(…) 메뉴 기본 설정: "Show Order Price in Ticks / Show Quantity in Money Risk / Show Quantity in % Risk" → 수량을 위험금액·위험%로 입력하는 모드.
  - 주문 미리보기: "estimated order cost, commission… warning or error messages", 사용자가 "Show order confirmation" 해제 가능.
  - `supportMultipleExitLevels` → 브래킷 "Add level"(여러 가격·수량의 분할 청산).

### IBKR TWS [문서]
- Mosaic Order Entry Panel (Last updated 2026-10-16) — https://www.ibkrguides.com/traderworkstation/mosaic-order-entry-panel.htm
  - 색 그룹 링크로 다른 창의 종목이 자동 로드. 클릭 한 번으로 "use the position size as the order quantity", "set the order price to the bid or ask".
  - 모드: Interactive("click-able Position and Bid/Mid/Ask ruler"), Simplified, Rapid Transmit(Submit 없이 Buy/Sell 즉시 전송).
- Advanced 버튼 (2025-10-14) — https://www.ibkrguides.com/traderworkstation/advanced-button.htm: Attach Stop Loss / Profit Taker / Bracket(체크 시 두 자식 자동 체크), One Cancels Other 그룹, Iceberg, All-or-None, Order Reference.
- Presets (2026-10-16) — https://www.ibkrguides.com/traderworkstation/define-order-preset-value.htm
  - 수량: 단위(주) 또는 "Amount to calculate the quantity based on the default amount", "Available Amount… based on the available bid or ask size". "Use closing position size if possible"(보유 시 청산 수량을 기본값). "Size Increment"(size wand·단축키 증감 단위).
  - 가격 기본: "Limit price… Pick from Bid, Ask, Last or Bid/Ask Midpoint… +/- offset… amount, percentage or ticks". 기본 주문유형 LIMIT.
  - 자식 주문: Target(이익실현) 가격 = Parent ± 오프셋 금액/%, "Apply offset to parent… actual fill price". Attached Stop = Parent ± 오프셋. Adjusted stop(트리거 도달 시 손절 유형 변경).
  - Precautionary Settings: 시장가 대비 "Percentage", "Number of Ticks" 벗어난 지정가, "Total Value Limit", "Size Limit" 초과 시 확인창.
- Check Risk Pre-Order (2025-08-26) — https://www.ibkrguides.com/traderworkstation/check-risk-pre-order.htm: 미전송 주문 우클릭 → Portfolio Relative P&L 그래프에 "red solid line… current portfolio", "blue dashed line… what-if… including the order(s)". 여러 주문 Ctrl 선택 가능.
- Color Grouping (2025-08-26) — https://www.ibkrguides.com/traderworkstation/color-grouping-linked-panels.htm: 창마다 Source / Destination / Source+Destination 역할.

### Webull / Moomoo
- Webull 주문 페이지 설정 [문서] — https://www.webullapp.com/learn/m19Ff9/X62LMV/Looking-to-Customize-Your-Stock-Trading-Page : 기본 계좌, 주문 페이지 스타일 "classic trading / big button trading", 기본 주문유형(limit/market), 기본 TIF(Day, GTC 선택), 기본 거래시간(정규/연장), "Show Scroll Bar for Price and Quantity", "Show Order Confirmation"(끌 수 있음).
- Webull 매수가능액 %·포지션 슬라이더(25/50/75/100): **미확인** (webull.com/help/faq/291 3회 타임아웃).
- Moomoo 주문 티켓 % 버튼·포지션 비율: **미확인** (topic3_802는 퀀트 전략 카드 문서이지 주문 티켓이 아님 — https://www.moomoo.com/us/support/topic3_802).
- 플로팅 창 vs 도킹, 모바일 시트: TWS Mosaic 레이아웃 문서는 받았지만(https://www.ibkrguides.com/traderworkstation/mosaic-layout.htm) 플로팅/도킹 규칙 세부는 읽지 않음 → **미확인**.

---

## 2. 포트 패널 (리스크·노출·손익)

### IBKR Risk Navigator [문서]
- 구조 (2025-08-26) — https://www.ibkrguides.com/traderworkstation/understanding-risk-navigator.htm: Risk Dashboard(상단 고정) / 탭셋(자산군) / Report Viewer(필드 추가·정렬, 탭별 독립) / Portfolio Relative P&L Graph / Report Selector.
- Risk Dashboard 필드 (2025-08-26) — https://www.ibkrguides.com/traderworkstation/risk-dashboard.htm: Net Liquidation, P&L(당일), Maintenance Margin, Initial Margin, VAR, Expected Shortfall, Average Beta(raw beta 합/포지션 수), Portfolio Beta(가중 베타 합). 경고 아이콘 = VAR/ES에서 제외된 포지션 목록, 새로고침 아이콘은 반영 안 된 변경이 있을 때만 표시.
- 베타 가중 (2025-08-26) — https://www.ibkrguides.com/traderworkstation/portfolio-beta-weighting.htm
  - 기준지수 기본 "S&P 500", 다른 지수나 개별 종목을 기준 계약으로 지정 가능, 포트폴리오별로 다름.
  - "Beta is calculated based on equal weighted daily returns over the last two years", 기간 변경 가능(최소 30일). 베타 수동 덮어쓰기(빨간 글자 표시, 우클릭 "Remove Manual Beta").
  - 필드: Beta, **Correlation**("correlation between the contract and the user-selected reference index"), Weight, Weighted Beta, "SPX (Beta Weighted) Delta = Delta × dollar-adjusted beta", "Beta Weighted Delta Dollars", "… % NLV", "Beta Delta Dollars % NLV (Beta-Adjusted Exposure)".
- Portfolio Relative P&L Graph — https://www.ibkrguides.com/traderworkstation/portfolio-relative-pnl-graph.htm: 가로축 기본 "+/- 30%", 기본 "Equal Percentage" vs "Beta Weighted Aggregation", 신뢰구간(1일 최악 손실) 기본 99.5%(95/99/99.5 선택), 레버리지 ETF는 목표 배율로 이동.
- 보고서 목록 — https://www.ibkrguides.com/traderworkstation/risk-nav-reports.htm: Risk by Industry / Country / Underlying / Position, VaR Report, P&L Pie Chart, "Measure by Price Change and Volatility Change"(시나리오 격자 → 다른 보고서에 drill-through).
- 시나리오 — https://www.ibkrguides.com/traderworkstation/scenario-analysis.htm: 가격·변동성 동시 충격, 주식 가격 −20% ↔ 변동성 +200% 명목(Y = −10X), "not to predict market outcomes".
- Risk Navigator Alarms (2026-10-16) — https://www.ibkrguides.com/traderworkstation/risk-navigator-alarms.htm: Delta/Gamma/Delta Dollars/Vega/Theta 임계치 → 소리·팝업·**주문 티켓 미리 생성**(수동 전송).
- 상관행렬(포트 내부 종목 간): **미확인**. 확인된 것은 기준지수와의 Correlation 필드뿐.

### IBKR PortfolioAnalyst [문서]
- Allocation 위젯 (2026-06-11) — https://www.ibkrguides.com/portfolioanalyst/performanceandstatements/pa-allocation.htm: "value and weight summarized by Asset Class, Region, Sector, Country and Financial Instrument, broken out by long and short positions". 차트 유형(파이/막대)은 **미확인**.

### 키움 [문서]
- [0302]/[4989] 잔고 탭: 총매입·총평가·총손익·수익률·실현손익·추정자산 (계산식은 §1). [0353] 당일매매일지 — https://download.kiwoom.com/hero4_help_new/0353.htm : "당일매수에 대한 당일 매도 / 당일매도전체", 손익·수익률(수수료·제세금 추정).
- [0731] 지수/업종상대비교차트 — https://download.kiwoom.com/hero4_help_new/0731.htm : [해외주요지수][미국업종][국내업종] 복수 선택, 기준일·기간 선택해 상대 비교(지수 대비 상대강도용).
- [0656] 인포스탁 섹터수익률비교 — https://download.kiwoom.com/hero4_help_new/0656.htm : 테마 5개까지, "단순비교 / 상대비교"(한 영역에 테마와 구성종목 수익률 겹쳐 그림), [분]/[일](테마는 분 비교 불가).

### 성과·저널 (참고) [문서]
- Tradervue R 모드 — https://www.tradervue.com/help/reports/risk_reporting : "R is defined as the amount of initial risk", 보고서를 $ 대신 R로, "only trades that have an initial risk set will be included".
- Tradervue 통계 — https://www.tradervue.com/help/reports/report_stats : SQN("should generally not be deemed reliable with less than 30 trades", R 모드에서만), 최대 연속 승/패, scratch trade 정의.
- Tradervue 시장 행태별 성과 — https://www.tradervue.com/help/reports/reports_mkt : 진입일 상대거래량(50MA 대비 %), 전일 상대거래량, 갭, Day Type(Inside/Trend Up/Trend Down/Outside 정의 명시), ATR(14), "Entry % of ATR", "Relative Volatility (TR/ATR)".
- Tradervue 태그 — https://www.tradervue.com/help/reports_tags : 태그별·태그 조합별 P&L·건수·거래량, aggregate/average 전환.
- TraderSync — https://tradersync.com/managing-setups-and-mistakes-for-deeper-trading-insights/ : Setup과 Mistake를 별도 태그로, Reports > Setup/Mistake 전용 보고서 + 전역 필터.

---

## 3. 알림 센터

### TradingView [문서]
- 유형 — https://www.tradingview.com/support/solutions/43000520149-introduction-to-tradingview-alerts/ : Price / Technical / Watchlist. 기술 알림 조건 = "reaches, exceeds, or falls below", "Reaches or exceeds a range's boundaries", "Moves up or down by a particular amount within a specified number of bars". 생성 경로: Alt+A, 툴바, Alert manager, 차트 우클릭, 선 우클릭, 가격축 "+".
- 빈도 — https://www.tradingview.com/support/solutions/43000474415-differences-between-alert-frequencies/ : Once only / Once per bar / Once per bar close / Once per minute or every time.
- Alerts Manager·Log — https://www.tradingview.com/support/solutions/43000595311-manage-alerts/ : 정렬 키 "Ticker, Name, Message, Date created, Time triggering", 목록 항목 숨김 설정, 상태 4종 "green Active / orange Stopped — Triggered / gray Stopped manually / red Stopped — Expired"(사유 표시), 차트에 알림 마크·드래그로 값 수정, 발동 시 라벨 깜빡임, 발동 이력은 Alerts Log에 자동 축적·CSV 내보내기.
- 워치리스트 알림 — https://www.tradingview.com/support/solutions/43000739708-watchlist-alerts-your-trading-edge/ : 한 알림이 목록 전 종목에 "functions independently for each symbol", 전 종목이 다 발동해야 종료, 목록에 종목을 추가/삭제하면 자동 반영, US 주식은 Extended 세션 계산 선택.

### IBKR [문서]
- 알림 종류 (2025-10-14) — https://www.ibkrguides.com/traderworkstation/alerts-and-notifications.htm : Price, Time, Margin, P&L, Trade, Percentage Change, Volume, Shortable Shares, Available Funds, 가격변동 알람, 거래량변화 알람.
- 구조 — https://www.ibkrguides.com/traderworkstation/set-pnl-alerts.htm : "Conditions area" + "Actions area", 조건 And/Or 결합, Preview 상자, 액션 = email·SMS·팝업·소리·**주문 실행**, 기본 지속 "remain active until you cancel it" 또는 만료일시 지정.
- 거래량 알람 — https://www.ibkrguides.com/traderworkstation/set-volume-change-activated-alarms.htm : 시세 줄의 Volume 필드·제목이 "turn red and start to blink", 알람 1개 = 실시간 시세 라인 1개 점유(보통 40줄 한도), "Preserve the alarm between sessions".
- 공지(Bulletins) (2026-10-16) — https://www.ibkrguides.com/traderworkstation/bulletins-and-system-status.htm : 메뉴바 상단 "flashing red Bulletin", 창 위치·크기 기억.

### 키움 [문서]
- [0156] 조건검색실시간 — https://download.kiwoom.com/hero4_help_new/0156.htm : [0150]에서 저장한 사용자조건을 실시간 적용, 리스트 자동 갱신. 옵션 "[자동삭제] 검색범위 이탈 종목 자동 삭제", "[종목연동] 새 종목 편입 시 열린 화면들이 그 종목으로 연동", "[소리]", 자동 추가/삭제 "잠시 멈춤" 버튼, 결과를 관심종목으로 등록. 조건검색은 "통합 및 KRX 시세 기준".
- [0130] 관심종목 신호 필드 — https://download.kiwoom.com/hero4_help_new/0130.htm : 뉴/공/검(조건검색)/시(시세감시)/리(리서치)/스(스탑로스)/탑(스탑주문) 약자, 색 = 일반 녹색·매도 파랑·매수 빨강. 뉴스 매수/매도 신호는 '신호관리자 설정 > 뉴스설정'의 단어 사전 기반.
- 신호관리자 화면 자체: **미확인**(012.htm은 수식관리자였음).

### 미확인 (알림)
- 알림 묶음(grouping)·중복 제거(dedupe)·우선순위·종목별 음소거·알림센터 레이아웃: 어떤 벤더 문서에서도 찾지 못함. 가장 가까운 1차 근거는 위의 TV 상태 4종·로그, IB 조건/액션 분리·지속 기간, 키움 자동삭제·소리 토글.
- 토스증권 알림 설정: **미확인**(corp.tossinvest.com FAQ 클라이언트 렌더 실패).

---

## 4. 수급·체결

### 키움 투자자별 (시간 단위가 핵심) [문서]
| 화면 | 단위 | 근거 |
|---|---|---|
| [0782] 시간대별투자자 | **시장·업종별** 시간대 매매동향, 데이터+차트 | https://download.kiwoom.com/hero4_help_new/0782.htm |
| [1051] 종목별 투자자별매매추이(잠정) | **종목별 장중 잠정**, "장중 5차까지 제공되는 거래소 데이터", 최종자료 집계시간 표시 | https://download.kiwoom.com/hero4_help_new/1051.htm |
| [0796] 종목별투자자 | 종목 **일별**. "당일 잠정정보 집계시간 9:30(외국인만), 10:00, 11:30, 13:20, 14:30", "확정 KRX 15시 35분, 20시 / NXT 20시 5분". 순매수추정평균가 = 순매수금액/순매수수량 | https://download.kiwoom.com/hero4_help_new/0796.htm |
| [0783] 투자자별당일추이, [0787] 당일매매현황, [0788] 순매수추이, [0789] 누적순매수, [0792]/[0793] 종목 순매수, [0798] 기관/외국인 동일순매매순위 | 제목만 확인(본문 미독) | download.kiwoom.com/hero4_help_new/07xx.htm |
- 투자자 분류(2012-07-16 KRX 변경): 기관계 = 금융투자·보험·투신·사모·은행·기타금융·연기금·국가/지자체. 현물과 파생 분류 다름(파생은 국가를 연기금 등에 합산) — 0782·1051 공통.
- 외국인 정보 두 기준: ① 거래소 기준(장내, [0796][0795][0799][1051]…) ② 외국인 매매한도 시스템(장내+장외, [0124][2000][0600][0785]…) — 0796.

### 키움 프로그램매매 [문서]
- [0770] 주식프로그램/투자자별매매 — https://download.kiwoom.com/hero4_help_new/0770.htm : 당일 프로그램 매수·매도·순매수·증감 + 일자별/차트 + 투자자별.
- [0778] 종목일별 프로그램매매추이 — https://download.kiwoom.com/hero4_help_new/0778.htm : "선택한 종목의 시간대별 프로그램매매추이". [0771] 베이시스별, [0772] 미체결/사전공시, [0773] 차익잔고추이, [0777] 누적추이(제목 확인).

### 체결강도·체결·호가잔량 [문서]
- 체결강도 정의([0101] 키움현재가) — https://download.kiwoom.com/hero4_help_new/0101.htm : "매수우위 주문을 매도우위 주문으로 나눈 후 백분율로 표시… 100% 이상이면 매수우위". [0110] 당일체결상세는 틱/분 간격으로 매도·매수호가·체결가·체결량·누적거래량·거래대금·체결강도 — https://download.kiwoom.com/hero4_help_new/0110.htm . [0112]는 "체결수량과 체결건수의 매수/매도 비율".
- 호가잔량 변화: [0166] 호가잔량급증 "설정한 시간단위 동안 매수/매도호가 잔량이 급증한 종목", [0167] 잔량율급증, [0165] 호가잔량상위 — https://download.kiwoom.com/hero4_help_new/0166.htm
- 순위 화면군(0161~0175): 신고가/신저가, 상하한가, 고저가근접, 가격급등락(분·일전 기준), 거래량급증·갱신, 매물대집중, 회전율 — https://download.kiwoom.com/hero4_help_new/0164.htm (관련화면 표).
- [0250] 종목매매동향(증권사/거래원별 누적순매수·막대그래프) — https://download.kiwoom.com/hero4_help_new/0250.htm

### 대량체결 정의 — 서로 다른 세 기준 [문서]
| 출처 | 정의 | URL |
|---|---|---|
| 키움 [0190] 대량체결상위 | "건당 매수체결금액이 지정된 조건의 건별금액을 초과하는 횟수", 대비 = 매수건수 − 매도건수, 1분 간격 자동 조회, 거래량/거래대금(백만) 토글, 지연·누락 경고 | https://download.kiwoom.com/hero4_help_new/0190.htm |
| Moomoo 앱(도움말) | 최근 200일 체결을 금액순 정렬, 상위 10% 초대형·10~30% 대형·30~55% 중형·나머지 소형. 매도호가 이상 체결 = 유입, 매수호가 이하 = 유출, 중립 제외. "Block Order Net Inflow = 초대형+대형 순유입". "inflow and outflow… has nothing to do with the rise and fall of stock price" | https://www.moomoo.com/us/support/topic3_458 |
| Moomoo OpenAPI(주석) | 전월 체결 평균 금액 기준: 평균 미만 소형, 10배 이상 대형, 나머지 중형(위 앱 기준과 다름) | https://openapi.moomoo.com/moomoo-api-doc/en/quote/get-capital-distribution.html |
| Webull Order Flow Distribution | "big orders… 25% largest amount… small… 25% smallest… thresholds adjusted according to the market capitalization" | https://www.webullapp.com/learn/courseware/BgU9SC/Order-Flow-Distribution |
- 설계 관점: 해외 앱의 유입/유출은 **체결 방향(틱 규칙)** 추정이지 투자자 유형이 아니다. 한국 투자자별(개인/외국인/기관)은 거래소 집계라 성격이 다르다. 둘을 같은 축에 섞지 말 것.
- Moomoo Capital Trend: "intraday, daily, weekly, and monthly capital trends for different-sized orders", 200일 이력, 가격×자금흐름 4사분면 해석 — https://www.moomoo.com/us/learn/detail-trade-overview-and-capital-trend-identify-institutional-investor-moves-with-moomoo-116907-240289283
- 토스 [실관측]: 종목 페이지 "개인·외국인·기관" 패널 = 일자별 부호 있는 수치 표(열 일자·개인·외국인·기관, 단위 미표기 — 주/원 **미확인**) + 헤더의 외국인·기관 순매수/순매도 순위.

---

## 5. 매크로

- 토스 [실관측]: 하단 상시 띠 = 달러 인덱스, 달러 환율, 나스닥, S&P 500, 필라델피아 반도체, VIX. 홈에 "지수 목록", "주요 일정".
- 키움 [문서]: [0760] 주요상품시세, [0730] 해외증시차트, [0731] 지수/업종상대비교(해외지수·미국업종·국내업종 겹쳐 비교) — https://download.kiwoom.com/hero4_help_new/0731.htm
- Koyfin [문서/제품]: "World Equity Indices, US Sectors, Countries, Factors, Global Yields, Recent IPOs, Currencies, World Economics, Commodities" 프리셋 대시보드, World Economic Dashboard + 국가별 Economic Calendar — https://www.koyfin.com/features/market-dashboards/
- IBKR 시나리오의 VIX 하한 가정(변동성 충격 계산) — https://www.ibkrguides.com/traderworkstation/scenario-analysis.htm
- 금리 곡선: TradingView 상단 제품 목록에 "Yield Curves", "Macro Maps" 존재(메뉴만 확인, 세부 **미확인**).

---

## 6. 시나리오·성과·캘린더·로테이션·VWAP·매물대

### 시나리오/트레이드 플랜 보드
- 1차 문서에 "트레이드 플랜 보드" 전용 화면은 **미확인**. 가장 가까운 것: IB What-If 포트폴리오(https://www.ibkrguides.com/traderworkstation/what-if-portfolios.htm, 목차만 확인) + Check Risk(주문 전 손익곡선 비교, https://www.ibkrguides.com/traderworkstation/check-risk-pre-order.htm), IB 시나리오 격자 drill-through(https://www.ibkrguides.com/traderworkstation/risk-nav-reports.htm), 키움 Stop/StopLoss 감시 리스트(조건+주문 미리 저장, https://download.kiwoom.com/hero4_help_new/0311.htm), IB 알람 → 주문 티켓 생성(https://www.ibkrguides.com/traderworkstation/risk-navigator-alarms.htm).

### 캘린더 [문서/실관측]
- TradingView — https://www.tradingview.com/support/solutions/43000759911-economic-calendar-track-all-major-market-events/ : 시각 → 국가 → **중요도 막대** → 이벤트, 열 "Actual / Forecast / Prior", 필터(국가, High importance, 기간: 어제·오늘·내일·이번주, 카테고리: 금리·인플레·채권…, 시간대), 이벤트를 차트에 오버레이(Settings > Events).
- 토스 [실관측] https://www.tossinvest.com/calendar : "증시캘린더" 탭 전체/경제지표/실적, 국내/해외, 주별/월별, 열 "날짜·일정·발표·예측·이전", "이번주 AI 요약"(예: "CPI 등 주요 경제지표 10개가 발표돼요").
- 키움 [0710] 증시캘린더 — https://download.kiwoom.com/hero4_help_new/0710.htm : 일/주/월, 유무상증자·신규상장·감자·액면교체·합병분할·의무예치, "[전체][증시일정][개인일정]", 개인일정 추가, 더블클릭 → 연관화면. [0697] 종목전체일정.

### 섹터 로테이션 — RRG [문서]
- StockCharts — https://chartschool.stockcharts.com/table-of-contents/chart-analysis/chart-types/relative-rotation-graphs-rrg-charts , https://help.stockcharts.com/charts-and-tools/other-charting-tools/rrg-charts
  - x = JdK RS-Ratio, y = JdK RS-Momentum, 둘 다 100 기준 정규화, 같은 벤치마크면 비교 가능.
  - 사분면: Leading(녹, +/+) → Weakening(황, +/−) → Lagging(적, −/−) → Improving(청, −/+), 이상적 회전은 시계방향.
  - 꼬리(trail): 점 하나 = 1기간(5분~1개월), "By default, the Period is set to 1 week", 현재 점은 주중 계속 갱신, 새 점은 주 시작에 추가. 꼬리 색 = 현재 사분면, 선 두께 = 중심(벤치마크)으로부터 거리.
  - 표: 사분면 순서(Leading→Improving→Weakening→Lagging) 안에서 중심 거리순 정렬.
  - 주간 vs 일간 RRG가 다르게 보일 수 있음 — 두 시간축 병행 권장.
  - RRG는 RRG Research 등록상표(구현 시 명칭 주의).
- 히트맵 기반 로테이션: Moomoo 히트맵 %Chg 기간 "intraday, 5m, 5D, 10D, 20D, 60D, 120D, 250D, Year" — https://www.moomoo.com/us/support/topic3_522

### VWAP / Anchored VWAP [문서]
- VWAP — https://www.tradingview.com/support/solutions/43000502018-volume-weighted-average-price-vwap/ : Typical Price (H+L+C)/3 × Volume 누적 / Volume 누적. Anchor Period로 리셋 주기, "Hide VWAP on 1D or Above".
- VWAP Auto Anchored — https://www.tradingview.com/support/solutions/43000652199-vwap-auto-anchored/ : Anchor = Auto(장중=Session, 1D=Month, 2D~10D=Quarter, 11D~60D=Year, 61D 초과=Decade) / Highest High·Lowest Low·Highest Volume(최근 Length 봉) / Session·Week·Month·Quarter·Year·Decade·Century / **Earnings / Dividends / Splits**. Source 기본 hlc3. 표준편차 밴드 #1~3, 밴드 단위 표준편차 또는 %.
- Anchored VWAP 드로잉 — https://www.tradingview.com/support/solutions/43000669764-anchored-vwap-drawing-tool/ : 사용자가 클릭한 봉부터 계산. 기원은 Paul Levine의 MIDAS(1995~97).

### Volume Profile / 매물대 [문서]
- 기본 개념 — https://www.tradingview.com/support/solutions/43000502040-volume-profile-indicators-basic-concepts/
  - 하위 시간봉으로 계산(예: 일 세션은 1분봉). up/down 거래량은 매수/매도가 아니라 **봉 방향**(close ≥ open = up).
  - POC(최대 거래량 가격), Profile High/Low, Value Area(기본 70%), VAH/VAL. VA 확장 알고리즘을 단계별로 명시(POC에서 위아래 행 비교·큰 쪽 추가, 동률이면 POC에 가까운 쪽, 거리도 같으면 위쪽).
  - 종류: Auto anchored / Fixed range / Periodic / Session / Session HD / Visible range.
- Fixed Range — https://www.tradingview.com/support/solutions/43000480324-fixed-range-volume-profile-indicator/ : 시간봉 순서 1,5,15,30,60,240,1D 중 구간 봉 수 < 5000 인 첫 시간봉 사용(주의: 같은 원문의 예시는 1분 다음 "3"분으로 넘어감 — 원문 목록과 예시 불일치, 전사 오류 아님), 5분 이하 구간이면 1초봉, 하위 데이터 없으면 차트 시간봉으로 대체. Rows Layout: Number of Rows 또는 Ticks Per Row.
- 키움 [0170] 매물대집중 — https://download.kiwoom.com/hero4_help_new/0170.htm : 매물대 수·기간·매물집중비율로 종목 검색, "지지, 저항에 대한 종목의 현재 위치".
- Moomoo Market Position Overview(보유원가 분포, 매물대의 비용 버전) — 정의가 **두 1차 문서에서 서로 반대**:
  - https://www.moomoo.com/us/manual/topic-14-58 : "Support… average cost of all **losing** positions", "Resistance… average cost of all **winning** positions".
  - https://www.moomoo.com/us/support/topic3_566 : "Resistance: the average price of **loss-making** positions", "Support: the average price of **profitable** positions". 추가로 90%/70% Position Cost Range, Degree of Overlap, Profit Ratio.
  - 해결하지 않고 병기(구현 시 정의를 우리가 명시해야 함).

---

## 7. 시장 지도·관계 지도

### 트리맵 히트맵 [문서]
- TradingView — https://www.tradingview.com/support/solutions/43000707144-how-to-set-up-a-heatmap-what-is-size-by-and-color-by/ , https://www.tradingview.com/support/solutions/43000766446-tradingview-heatmaps-from-global-trends-to-details/
  - Size by 기본: 주식 = Market cap. 대안: Volume 1D/1W/1M, "Price × Volume (Turnover)", Mono size. 크기가 정렬 순서도 결정.
  - Color by 기본 Change 1D %, 대안: 1h/4h, 1W~1Y·YTD, Pre/Post-market, **Relative Volume**, Volatility, Gap. "metrics that can only grow in one direction, such as Relative Volume, use a single-color intensity scale".
  - 범례 구간 = 버튼(클릭하면 그 구간 종목 숨김 = 필터). 호버 = 가격+size 값+color 값. 주식은 섹터로 그룹, 섹터 이름 클릭 → 그 섹터만 확대.
- Finviz — https://finviz.com/knowledge-base/market-data-research/maps-groups/map-view : 시총 크기·성과 색, 색 모드 Daily(기본)~1Y, 호버 툴팁, 클릭 → 종목 페이지, 섹터/산업 확대. 새 뷰: 52주 고저 낙폭, Insider Trading, Themes.
- Moomoo — https://www.moomoo.com/us/support/topic3_522 : 섹터 면적 = 전체면적 × 섹터 시총/전체 시총, Market Cap/Volume/Turnover, Top 30/Top 50/All, 색 규칙 "Green Up/Red Down" 또는 "Red Up/Green Down" 선택(한국식 적상청하 대응).
- Webull Industry Heatmap — https://www.webullapp.com/learn/courseware/qm3I9m/Industry-Heatmap : 면적 = 시총, 색 농도 = 등락, "View all" → 산업별 상위 상승 종목.
- 토스 [실관측]: 홈 "지금 뜨는 산업 — 요즘 어디로 돈이 몰리는지 보여요… 거래대금 순으로도 볼 수 있어요", 실시간 차트 필터(토스증권 거래대금/거래량, 거래대금, 거래량, 급상승, 급하락, "실시간 투자위험 주식 숨기기", 열 "토스증권 거래 비율·산업·AI 요약").

### 관계·공급망 [문서]
- Moomoo Industrial Chain — https://www.moomoo.com/us/learn/detail-how-to-use-industrial-chain-71433-220883182 : Market > US > Industrial chain, **상류·중류·하류** 분업과 관련 종목, 종목 상세 > Company > Sector > Industry Chain. API 체인 유형 "CHAIN / PARALLEL / UP_MID_DOWN" — https://openapi.moomoo.com/moomoo-api-doc/en/quote/get-industrial-chain-list.html
- 키움 [0659] 인포스탁 섹터그룹별 구성종목 — https://download.kiwoom.com/hero4_help_new/0659.htm : 테마 검색 또는 종목 입력 → 그 종목이 속한 테마와 동일 테마 종목, "[일전] 입력 → 기간수익률", 상승/하락 종목 수.
- Bloomberg 공급망(참고, 마케팅 페이지) — https://professional.bloomberg.com/institutions/corporations/supply-chain/ : "500,000+ unique relationships… more than 100,000" 기업, 2006년부터 이력, 상·하류 관계. SPLC 화면 세부는 **미확인**.
- Force-directed 그래프 뷰를 제공하는 벤더 1차 문서: **미확인**(Moomoo는 트리/체인형, Kiwoom은 목록형).

---

## 8. 관심·워치 목록

- 키움 [0130] 관심종목 — https://download.kiwoom.com/hero4_help_new/0130.htm : 사용자 그룹 외 주요지수·그룹사·리서치·**테마종목** 바로 조회, 그룹 버튼화, 돌려보기(그룹 순회), 템플릿에 마지막 그룹·필드 저장, 종목분류(관/위/경/주/투/신/증/정)·신호 필드, 드래그=복사·Shift+드래그=이동, 북마크(배경색), 빈칸 메모, 복수 종목 연동 시 대상 화면이 M×N으로 분할. 시세 선택 통합/KRX/NXT, NXT 가능 종목 표시.
- 키움 돌려보기/신호수신 — https://download.kiwoom.com/hero4_help_new/0120.htm (공통): 자동/수동 돌려보기, 조회그룹은 관심그룹·지수·업종구성·순위정보, 종목메모(시세 조회 시 아이콘·팝업).
- 키움 종목분류기호(공통 표) — https://download.kiwoom.com/hero4_help_new/0164.htm : 거래정지·단기과열·이상급등·공매과열·관리·투자주의/경고/위험·증거금100% 등 약자와 툴팁.
- TradingView 워치리스트 알림(§3).
- 토스 [실관측]: 사이드 "관심 / 최근 본 / 실시간", "관심 주식 TOP 10 — 관심 그룹에 담아보세요", 종목 헤더 "메모 작성", "종목 이름을 누르면 다른 종목을 검색해서 바로 이동".
- IBKR 색 그룹(§1): 워치리스트 선택 → 주문·차트 동기.

---

## 9. 미확인 목록 (요약)
- Webull: % of buying power / position slider(25/50/75/100), 데스크톱 주문 티켓, 히트맵 데스크톱 세부, 옵션 체인.
- Moomoo: 주문 티켓 % 버튼, 옵션 체인, 섹터 로테이션 화면.
- IBKR: 포트 내부 상관행렬, Market Scanner 유형 세부, 옵션 체인, Mosaic 플로팅/도킹 규칙.
- 토스: 호가 패널(로그인), 알림 설정, 손절 예상손실·OCO, 가격 기본값.
- 키움: 신호관리자 화면, 테마 화면 번호 전체 목록, 화면 이미지 속 필드명(텍스트로 제공되지 않은 것).
- 전 벤더: 알림 grouping/dedupe/priority/종목별 mute, 트레이드 플랜 보드, force-directed 관계 뷰, Koyfin RRG.

---

## 10. 설계에 가져올 것 (근거 연결)

### 주문 창
1. **가격 기본값을 설정값으로**: Bid/Ask/Last/Mid 선택 + 금액·%·틱 오프셋(IB presets). 키움도 "자동(현재가)" 기본 가격을 설정에 저장. → 매수 기본 = 최우선매도호가 등 정책을 화면이 아닌 백엔드 설정에서 받아 표시.
2. **수량 = 비율 버튼 + 정확 입력 공존**: 토스 10/25/50/최대, 키움 "예수금의 N%"(직접 입력 시 자동 체크 해제), 매도는 "잔고 100%", 정정은 "미체결 100%". IB "Use closing position size"(보유 시 청산 수량 기본). → 비율 클릭 시 정수 주 내림, 사용자가 숫자를 치면 비율 모드 해제.
3. **수량을 위험으로 입력**: TV Order Ticket "Quantity in Money Risk / % Risk". → 손절가 입력 시 위험 예산→수량 역산, 총 주문 금액·주문 가능 금액(토스)과 같은 줄에 예상 손실 표시.
4. **전송 전 리스크 미리보기**: IB Check Risk(현재 vs what-if 손익곡선), TV order preview(비용·수수료·경고). → 미리보기에 포트 노출 변화·예상 손실·경고를 함께.
5. **오입력 가드**: IB Precautionary(시장가 대비 % / 틱 수 / 총액 / 수량 한도 → 확인창), 키움 엔터키 주문 해제 옵션.
6. **브래킷은 포지션 단위와 주문 단위를 구분**: TV position brackets(부분체결·분할진입에도 포지션 전체 보호), Brackets Management 규칙(수량 변경 시 자동 수정, 청산 시 자동 취소, 변경은 알림으로 통지). 한 번에 매도 주문 하나라는 우리 제약이면 "포지션 브래킷 1쌍" 모델이 맞음.

### 포트 패널
1. **상단 고정 Risk Dashboard 필드 세트**: 순자산, 당일 손익, VaR/ES, 포트 베타(IB). 계산에서 빠진 포지션은 경고 아이콘으로 목록 노출(IB) — 우리 NOT_READY 원칙과 일치.
2. **베타 가중 노출을 금액·%NLV로**: 기준지수 기본(S&P 500 ↔ KOSPI/KOSDAQ로 대응), 2년 일간 동일가중 베타, 수동 덮어쓰기는 다른 색으로 표시(IB).
3. **배분은 롱/숏 분리 + 섹터·지역·자산군 축**(IB PA Allocation).
4. **가격 충격 손익곡선**: ±30% 기본 가로축, 동일% vs 베타가중 토글, 1일 신뢰구간 표시(IB).
5. **성과는 R로 정규화**하고 초기 위험이 없는 거래는 제외(Tradervue), 셋업·실수 태그 분리(TraderSync), 진입일 상대거래량·갭·ATR 대비 진입 위치 같은 시장 조건별 분해(Tradervue market behavior). SQN은 30건 미만 신뢰 낮음 표기.
6. **지수·업종 대비 상대 비교 차트**(키움 0731/0656 상대비교) — 종목 카드 옆 상대강도.

### 알림 센터
1. **상태 4종을 색과 사유로**: Active / Stopped-Triggered / Stopped-manually / Expired(TV). 발동 이력은 로그로 축적·내보내기.
2. **조건과 액션 분리**: 조건(And/Or) + 액션(팝업·소리·메시지·주문 티켓 생성 — 전송은 수동)(IB). 지속 기간 기본값과 만료일 명시.
3. **목록 단위 알림**: 워치리스트 1개 조건 → 종목별 독립 발동, 목록 변경 자동 반영(TV). 조건검색 실시간의 자동삭제·종목연동·소리 토글(키움 0156).
4. **빈도 정책을 알림마다**: once / per bar / per bar close / every time(TV) — 중복 억제 정책은 벤더 문서에 없으므로 우리가 정의(미확인 영역).
5. **관심목록 행에 신호 약자 열**(뉴/공/검/시/스/탑, 매수=빨강·매도=파랑)(키움 0130).

### 수급·체결
1. **투자자별은 세 단위를 분리**: 시장/업종 시간대(0782), 종목 장중 잠정 5차(1051), 종목 일별 확정(0796). 각 값에 "잠정/확정·집계 시각"을 붙인다(0796의 9:30/10:00/11:30/13:20/14:30, 확정 15:35/20:00, NXT 20:05).
2. **대량체결 정의를 화면에 명시**: 건당 금액 임계 초과 건수와 매수−매도 건수(키움 0190), 분위수 기반 크기 구분(Moomoo 10/30/55%, Webull 25/25). 방향 판정(매도호가 이상=유입)은 투자자 유형이 아님을 표기.
3. **체결강도 = 매수체결/매도체결 ×100**(키움 0101), 틱/분 간격 리스트(0110)와 함께.
4. **호가잔량 변화는 "설정 시간 동안 급증"**(키움 0166/0167) 같은 시간창 지표로, 호가창은 잔량 막대 배경(키움 4989).
5. **프로그램매매는 시장 전체와 종목별 시간대 추이 둘 다**(0770, 0778).

### 매크로
1. **상시 하단 띠**: 달러인덱스·환율·나스닥·S&P·SOX·VIX(토스) + 국내 지수. 
2. **해외 지수·미국 업종을 국내 업종과 같은 축에서 상대 비교**(키움 0731).
3. **프리셋 대시보드 묶음**: 지수·섹터·금리·통화·원자재·경제지표(Koyfin).
4. 이벤트를 차트 위에 오버레이(TV 캘린더 Events).

### 시나리오·성과·캘린더·로테이션·VWAP·매물대
1. **캘린더 열 = 시각·국가·중요도·이벤트·발표/예측/이전**(TV·토스), 필터 = 국가·중요도·기간·카테고리·시간대. 국내 기업 이벤트(증자·감자·상장)는 키움 0710 분류 참고.
2. **RRG**: RS-Ratio×RS-Momentum, 100 기준, 시계방향 사분면, 꼬리(기본 주간, 점=기간), 꼬리 색=현재 사분면, 표는 사분면→중심거리순. 일간·주간 두 판.
3. **Anchored VWAP 앵커 목록**: 세션/주/월/분기/연 + 최근 N봉 최고가·최저가·최대거래량 + **실적·배당·분할 이벤트**(TV). 밴드는 표준편차 1~3.
4. **볼륨 프로파일**: POC·VAH·VAL(70%), VA 확장 규칙 그대로, up/down은 봉 방향이라는 한계 표기, 고정 구간은 하위 시간봉 자동 선택(봉 수<5000).
5. **보유원가 분포는 지지/저항 정의를 우리 문서에 고정**(Moomoo 두 문서가 반대).
6. 시나리오 보드는 벤더 근거가 약함 → IB what-if + 키움 감시주문 리스트 조합을 출발점으로.

### 시장 지도·관계 지도
1. **크기·색 지표를 바꿀 수 있는 트리맵**: 크기 = 시총/거래대금/동일, 색 = 기간 수익률·상대거래량·갭(단방향 지표는 단색 농도)(TV).
2. **범례 구간 = 필터 버튼**(TV), 섹터 이름 클릭 → 섹터만 확대(TV·Finviz).
3. **한국식 색 규칙 선택**(Moomoo Red Up/Green Down 옵션).
4. **"돈이 몰리는 산업" = 거래대금 순 정렬 뷰**(토스).
5. **관계는 상류·중류·하류 단계형 뷰**(Moomoo Industrial Chain) + 종목→소속 테마→동일 테마 종목(키움 0659). force-directed는 벤더 선례 미확인.

### 관심·워치 목록
1. **그룹 버튼 + 시스템 그룹**(지수 구성·테마·순위)을 사용자 그룹과 같은 자리에서(키움 0130).
2. **선택 동기화를 색 그룹으로**: Source/Destination 역할(IB), 키움 종목연동.
3. **행 단위 메모·북마크·위험 분류 약자**(키움).
4. **돌려보기**(그룹 자동 순회) — 많은 후보를 한 화면에서 순차 확인(키움).
5. **최근 본·관심·실시간 사이드 탭**(토스).

---

### 조사 방법 기록
- 검색: DuckDuckGo HTML/Lite(10초 간격으로 순차 실행해야 통과), Naver(한국어). Google·Brave·Yahoo는 차단/빈 응답, Bing은 무관한 결과.
- 원문 캐시(약 5 MB)는 임시 자료라 조사 세션 scratch 에만 두었고 정리했다(2026-10-18) — 근거는 위 URL 을 다시 열어 확인한다.
