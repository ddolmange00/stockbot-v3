# GPT-PROPOSAL-0002 — KIS realtime frame field contract research

- status: READY_FOR_CLAUDE_REVIEW
- prepared: 2026-09-21 KST
- request: CLAUDE-REQUEST-0004
- scope: S8 E HOT stream / IN-0056
- evidence rule: Korea Investment official `koreainvestment/open-trading-api` is primary. Anything not proven there is marked unconfirmed.

## Sources checked

- H0STCNT0 / H0STASP0 / H0NXCNT0 current column lists:
  https://github.com/koreainvestment/open-trading-api/blob/main/examples_user/domestic_stock/domestic_stock_functions_ws.py
- H0STCNT0 Korean mapping + numeric conversion list + wire envelope example:
  https://github.com/koreainvestment/open-trading-api/blob/main/examples_llm/domestic_stock/ccnl_krx/chk_ccnl_krx.py
- H0STASP0 Korean mapping + numeric conversion list + wire envelope:
  https://github.com/koreainvestment/open-trading-api/blob/main/examples_llm/domestic_stock/asking_price_krx/chk_asking_price_krx.py
- H0NXCNT0 current:
  https://github.com/koreainvestment/open-trading-api/blob/main/examples_llm/domestic_stock/ccnl_nxt/ccnl_nxt.py
- HDFSCNT0 current:
  https://github.com/koreainvestment/open-trading-api/blob/main/examples_user/overseas_stock/overseas_stock_functions_ws.py
- legacy domestic enum comment:
  https://github.com/koreainvestment/open-trading-api/blob/main/legacy/Sample01/kis_domstk_ws.py
- legacy domestic + overseas raw dispatcher:
  https://github.com/koreainvestment/open-trading-api/blob/main/legacy/websocket/python/ws_domestic%2Boverseas_stock.py

### Format convention in the tables

The WebSocket payload is a `|` envelope and `^`-separated fields. KIS' current check scripts receive columns as strings/DataFrame values and explicitly convert the documented numeric columns with `pd.to_numeric`. Therefore "format" below is the **semantic parse required by our adapter**, not a claim about a fixed-width binary wire type.

## 1. H0STCNT0 — official 46-column order

The coder's critical indexes are confirmed: **0,1,2,12,13,21,33,35 are exactly correct** in the current official list.

| idx | id | KIS Korean mapping | semantic parse |
|---:|---|---|---|
| 0 | `MKSC_SHRN_ISCD` | 유가증권 단축 종목코드 | code |
| 1 | `STCK_CNTG_HOUR` | 주식 체결 시간 | HHMMSS |
| 2 | `STCK_PRPR` | 주식 현재가 | numeric price |
| 3 | `PRDY_VRSS_SIGN` | 전일 대비 부호 | code |
| 4 | `PRDY_VRSS` | 전일 대비 | numeric signed price diff |
| 5 | `PRDY_CTRT` | 전일 대비율 | numeric ratio/% |
| 6 | `WGHN_AVRG_STCK_PRC` | 가중 평균 주식 가격 | numeric price |
| 7 | `STCK_OPRC` | 주식 시가 | numeric price |
| 8 | `STCK_HGPR` | 주식 최고가 | numeric price |
| 9 | `STCK_LWPR` | 주식 최저가 | numeric price |
| 10 | `ASKP1` | 매도호가1 | numeric price |
| 11 | `BIDP1` | 매수호가1 | numeric price |
| 12 | `CNTG_VOL` | 체결 거래량 | numeric qty |
| 13 | `ACML_VOL` | 누적 거래량 | numeric qty |
| 14 | `ACML_TR_PBMN` | 누적 거래 대금 | numeric money |
| 15 | `SELN_CNTG_CSNU` | 매도 체결 건수 | numeric count |
| 16 | `SHNU_CNTG_CSNU` | 매수 체결 건수 | numeric count |
| 17 | `NTBY_CNTG_CSNU` | 순매수 체결 건수 | numeric count |
| 18 | `CTTR` | 체결강도 | numeric ratio |
| 19 | `SELN_CNTG_SMTN` | 총 매도 수량 | numeric qty |
| 20 | `SHNU_CNTG_SMTN` | 총 매수 수량 | numeric qty |
| 21 | `CCLD_DVSN` | 체결구분 | code |
| 22 | `SHNU_RATE` | 매수비율 | numeric ratio/% |
| 23 | `PRDY_VOL_VRSS_ACML_VOL_RATE` | 전일 거래량 대비 등락율 | numeric ratio/% |
| 24 | `OPRC_HOUR` | 시가 시간 | HHMMSS |
| 25 | `OPRC_VRSS_PRPR_SIGN` | 시가대비구분 | code |
| 26 | `OPRC_VRSS_PRPR` | 시가대비 | numeric signed price diff |
| 27 | `HGPR_HOUR` | 최고가 시간 | HHMMSS |
| 28 | `HGPR_VRSS_PRPR_SIGN` | 고가대비구분 | code |
| 29 | `HGPR_VRSS_PRPR` | 고가대비 | numeric signed price diff |
| 30 | `LWPR_HOUR` | 최저가 시간 | HHMMSS |
| 31 | `LWPR_VRSS_PRPR_SIGN` | 저가대비구분 | code |
| 32 | `LWPR_VRSS_PRPR` | 저가대비 | numeric signed price diff |
| 33 | `BSOP_DATE` | 영업 일자 | YYYYMMDD |
| 34 | `NEW_MKOP_CLS_CODE` | 신 장운영 구분 코드 | code |
| 35 | `TRHT_YN` | 거래정지 여부 | Y/N |
| 36 | `ASKP_RSQN1` | 매도호가 잔량1 | numeric qty |
| 37 | `BIDP_RSQN1` | 매수호가 잔량1 | numeric qty |
| 38 | `TOTAL_ASKP_RSQN` | 총 매도호가 잔량 | numeric qty |
| 39 | `TOTAL_BIDP_RSQN` | 총 매수호가 잔량 | numeric qty |
| 40 | `VOL_TNRT` | 거래량 회전율 | numeric ratio/% |
| 41 | `PRDY_SMNS_HOUR_ACML_VOL` | 전일 동시간 누적 거래량 | numeric qty |
| 42 | `PRDY_SMNS_HOUR_ACML_VOL_RATE` | 전일 동시간 누적 거래량 비율 | numeric ratio/% |
| 43 | `HOUR_CLS_CODE` | 시간 구분 코드 | code |
| 44 | `MRKT_TRTM_CLS_CODE` | 임의종료구분코드 | code |
| 45 | `VI_STND_PRC` | 정적VI발동기준가 | numeric price |

### CCLD_DVSN

The official legacy KIS sample explicitly documents only **1 = 매수(+), 3 = 장전, 5 = 매도(-)** for H0STCNT0. I found no additional CCLD_DVSN values in the current or legacy official repository search. This is strong evidence for the current three-code parser, but it is **not the same as an API-contract statement that no other code can ever appear**. Keep unknown = Malformed/unsupported-evidence (fail-honest), log the raw value, and widen only from an official update or live capture plus KIS confirmation.

Do not reuse this enum blindly for NXT: H0NXCNT0 calls field 21 `CNTG_CLS_CODE`, not `CCLD_DVSN`.

## 2. H0STASP0 — official 59-column order

The requested ranges are confirmed: asks **3–12**, bids **13–22**, ask sizes **23–32**, bid sizes **33–42**, totals **43/44**.

| idx | id | KIS Korean mapping | semantic parse |
|---:|---|---|---|
| 0 | `MKSC_SHRN_ISCD` | 유가증권 단축 종목코드 | code |
| 1 | `BSOP_HOUR` | 영업 시간 | HHMMSS |
| 2 | `HOUR_CLS_CODE` | 시간 구분 코드 | code |
| 3 | `ASKP1` | 매도호가1 | numeric price |
| 4 | `ASKP2` | 매도호가2 | numeric price |
| 5 | `ASKP3` | 매도호가3 | numeric price |
| 6 | `ASKP4` | 매도호가4 | numeric price |
| 7 | `ASKP5` | 매도호가5 | numeric price |
| 8 | `ASKP6` | 매도호가6 | numeric price |
| 9 | `ASKP7` | 매도호가7 | numeric price |
| 10 | `ASKP8` | 매도호가8 | numeric price |
| 11 | `ASKP9` | 매도호가9 | numeric price |
| 12 | `ASKP10` | 매도호가10 | numeric price |
| 13 | `BIDP1` | 매수호가1 | numeric price |
| 14 | `BIDP2` | 매수호가2 | numeric price |
| 15 | `BIDP3` | 매수호가3 | numeric price |
| 16 | `BIDP4` | 매수호가4 | numeric price |
| 17 | `BIDP5` | 매수호가5 | numeric price |
| 18 | `BIDP6` | 매수호가6 | numeric price |
| 19 | `BIDP7` | 매수호가7 | numeric price |
| 20 | `BIDP8` | 매수호가8 | numeric price |
| 21 | `BIDP9` | 매수호가9 | numeric price |
| 22 | `BIDP10` | 매수호가10 | numeric price |
| 23 | `ASKP_RSQN1` | 매도호가 잔량1 | numeric qty |
| 24 | `ASKP_RSQN2` | 매도호가 잔량2 | numeric qty |
| 25 | `ASKP_RSQN3` | 매도호가 잔량3 | numeric qty |
| 26 | `ASKP_RSQN4` | 매도호가 잔량4 | numeric qty |
| 27 | `ASKP_RSQN5` | 매도호가 잔량5 | numeric qty |
| 28 | `ASKP_RSQN6` | 매도호가 잔량6 | numeric qty |
| 29 | `ASKP_RSQN7` | 매도호가 잔량7 | numeric qty |
| 30 | `ASKP_RSQN8` | 매도호가 잔량8 | numeric qty |
| 31 | `ASKP_RSQN9` | 매도호가 잔량9 | numeric qty |
| 32 | `ASKP_RSQN10` | 매도호가 잔량10 | numeric qty |
| 33 | `BIDP_RSQN1` | 매수호가 잔량1 | numeric qty |
| 34 | `BIDP_RSQN2` | 매수호가 잔량2 | numeric qty |
| 35 | `BIDP_RSQN3` | 매수호가 잔량3 | numeric qty |
| 36 | `BIDP_RSQN4` | 매수호가 잔량4 | numeric qty |
| 37 | `BIDP_RSQN5` | 매수호가 잔량5 | numeric qty |
| 38 | `BIDP_RSQN6` | 매수호가 잔량6 | numeric qty |
| 39 | `BIDP_RSQN7` | 매수호가 잔량7 | numeric qty |
| 40 | `BIDP_RSQN8` | 매수호가 잔량8 | numeric qty |
| 41 | `BIDP_RSQN9` | 매수호가 잔량9 | numeric qty |
| 42 | `BIDP_RSQN10` | 매수호가 잔량10 | numeric qty |
| 43 | `TOTAL_ASKP_RSQN` | 총 매도호가 잔량 | numeric qty |
| 44 | `TOTAL_BIDP_RSQN` | 총 매수호가 잔량 | numeric qty |
| 45 | `OVTM_TOTAL_ASKP_RSQN` | 시간외 총 매도호가 잔량 | numeric qty |
| 46 | `OVTM_TOTAL_BIDP_RSQN` | 시간외 총 매수호가 잔량 | numeric qty |
| 47 | `ANTC_CNPR` | 예상 체결가 | numeric price |
| 48 | `ANTC_CNQN` | 예상 체결량 | numeric qty |
| 49 | `ANTC_VOL` | 예상 거래량 | numeric qty |
| 50 | `ANTC_CNTG_VRSS` | 예상 체결 대비 | numeric signed price diff |
| 51 | `ANTC_CNTG_VRSS_SIGN` | 예상 체결 대비 부호 | code |
| 52 | `ANTC_CNTG_PRDY_CTRT` | 예상 체결 전일 대비율 | numeric ratio/% |
| 53 | `ACML_VOL` | 누적 거래량 | numeric qty |
| 54 | `TOTAL_ASKP_RSQN_ICDC` | 총 매도호가 잔량 증감 | numeric signed qty |
| 55 | `TOTAL_BIDP_RSQN_ICDC` | 총 매수호가 잔량 증감 | numeric signed qty |
| 56 | `OVTM_TOTAL_ASKP_ICDC` | 시간외 총 매도호가 증감 | numeric signed qty |
| 57 | `OVTM_TOTAL_BIDP_ICDC` | 시간외 총 매수호가 증감 | numeric signed qty |
| 58 | `STCK_DEAL_CLS_CODE` | 주식 매매 구분 코드 | code |

### ANTC_CNPR opinion

`ANTC_CNPR` is explicitly KIS' **예상 체결가**, with expected quantity/volume/diff fields alongside it. It is useful for pre-open/auction/single-price context, but it must **not** be projected into normal best bid/ask. Recommended normalized model: retain the ordinary depth independently; retain an auction/expected-match subrecord (`anticipated_price`, `anticipated_qty`, `anticipated_volume`, etc.). A frame with zero two-sided depth but populated ANTC fields is auction information, not a synthetic spread.

## 3. H0NXCNT0 (NXT) vs H0STCNT0

Current official KIS list: **46 fields**, same positional layout as H0STCNT0 except index 21 is named `CNTG_CLS_CODE` instead of `CCLD_DVSN`. The remaining 45 identifiers are positionally the same in the published list.

Implementation recommendation:
- Reuse the structural 46-field decoder only if field 21 is supplied as a venue-specific semantic adapter.
- Do **not** alias `CNTG_CLS_CODE` to the KRX `CCLD_DVSN` 1/3/5 enum without evidence; the official repo gives the name/order but I did not find an exhaustive NXT value table.
- Preserve venue (`KRX` vs `NXT`) in the normalized event so identical field shapes do not erase execution venue.

Official:
https://github.com/koreainvestment/open-trading-api/blob/main/examples_user/domestic_stock/domestic_stock_functions_ws.py
https://github.com/koreainvestment/open-trading-api/blob/main/examples_llm/domestic_stock/ccnl_nxt/ccnl_nxt.py

## 4. HDFSCNT0 (overseas trade) — schema drift exists; do not reuse the KR parser

### Current official example (main branch)

Current `examples_user/overseas_stock/overseas_stock_functions_ws.py` publishes **25 fields**, in this order:

| idx | id | semantic name |
|---:|---|---|
| 0 | `SYMB` | 종목코드 |
| 1 | `ZDIV` | 소수점자리수 |
| 2 | `TYMD` | 현지영업일자 |
| 3 | `XYMD` | 현지일자 |
| 4 | `XHMS` | 현지시간 |
| 5 | `KYMD` | 한국일자 |
| 6 | `KHMS` | 한국시간 |
| 7 | `OPEN` | 시가 |
| 8 | `HIGH` | 고가 |
| 9 | `LOW` | 저가 |
| 10 | `LAST` | 현재가 |
| 11 | `SIGN` | 대비구분 |
| 12 | `DIFF` | 전일대비 |
| 13 | `RATE` | 등락율 |
| 14 | `PBID` | 매수호가 |
| 15 | `PASK` | 매도호가 |
| 16 | `VBID` | 매수잔량 |
| 17 | `VASK` | 매도잔량 |
| 18 | `EVOL` | 체결량 |
| 19 | `TVOL` | 거래량 |
| 20 | `TAMT` | 거래대금 |
| 21 | `BIVL` | 매도체결량 |
| 22 | `ASVL` | 매수체결량 |
| 23 | `STRN` | 체결강도 |
| 24 | `MTYP` | 시장구분 |

Official current file:
https://github.com/koreainvestment/open-trading-api/blob/main/examples_user/overseas_stock/overseas_stock_functions_ws.py

### Legacy official example

The official legacy websocket sample describes **26 semantic fields**, with an extra leading **실시간종목코드** before 종목코드. That is a real version difference from today's 25-field current example, not a KR-style 46-field packet.

Legacy:
https://github.com/koreainvestment/open-trading-api/blob/main/legacy/websocket/python/ws_domestic%2Boverseas_stock.py

**Decision:** HDFSCNT0 cannot reuse the H0STCNT0 parser. Moreover, freeze the provider schema by observed field count/version: support the current 25-field schema as the target; if live capture delivers legacy 26 fields, classify it as a known alternate schema only after pinning the leading field semantics. Do not silently shift indexes.

## 5. Both-sides-empty H0STASP0 / pre-open / VI

**Unconfirmed as a live-wire fact.** I checked current KIS H0STASP0 column definitions, current/legacy samples, and searchable official repo examples; I did not find an official captured frame proving that both 10-level sides arrive all-zero during pre-open or VI.

What is confirmed:
- H0STASP0 carries `ANTC_CNPR/ANTC_CNQN/ANTC_VOL` and related anticipated-match fields.
- Therefore auction state has a first-class representation independent of normal depth.

Recommendation under the frozen six-state quality vocabulary:
- do **not** add a seventh canonical `EMPTY` quality just from this uncertainty;
- a zero-depth frame should remain fail-honest as MISSING/DEGRADED with a reason such as `NO_TWO_SIDED_DEPTH` / `AUCTION_ONLY`, while retaining ANTC facts;
- decide whether zero-depth is a normal auction condition only after a real capture or explicit KIS confirmation.
- negative prices/sizes are never the same as zero padding; they remain malformed.

## 6. WebSocket encryption flag (first envelope field)

Current KIS check scripts document the envelope generically as:
`encryption flag | TR_ID | count | caret payload`, flag 0 = unencrypted, 1 = encrypted.

However, the official legacy dispatcher gives the useful behavioral evidence:
- `data[0] == '0'`: H0STASP0, H0STCNT0, HDFSCNT0 and ordinary market-data frames are parsed directly.
- `data[0] == '1'`: account execution/notice TRs such as H0STCNI0/H0STCNI9 and H0GSCNI0/H0GSCNI9 are decrypted with the subscription-returned AES key/IV.

Official legacy dispatcher:
https://github.com/koreainvestment/open-trading-api/blob/main/legacy/websocket/python/ws_domestic%2Boverseas_stock.py

So for the S8 E market-data scope, refusing an encrypted H0STCNT0/H0STASP0/H0NXCNT0/HDFSCNT0 packet is a conservative policy **but not a proof that KIS can never encrypt those TRs**. Better boundary:
- market-data decoder accepts only flag 0 today and raises explicit `UNSUPPORTED_ENCRYPTED_MARKET_DATA` on flag 1;
- account-notice decoder is a separate encrypted channel/owner;
- log TR_ID + flag on unsupported input, never try to parse ciphertext as carets.
## 7. Direct answer to the current coder assumptions

| assumption | verdict |
|---|---|
| H0STCNT0 has 46 columns | **CONFIRMED** |
| idx 0/1/2 = symbol/time/price | **CONFIRMED** |
| idx 12/13 = trade qty / accumulated volume | **CONFIRMED** |
| idx 21 = CCLD_DVSN | **CONFIRMED for KRX H0STCNT0** |
| idx 33 = BSOP_DATE | **CONFIRMED** |
| idx 35 = TRHT_YN | **CONFIRMED** |
| CCLD_DVSN allowed 1/3/5 | **official sample documents these 3; exhaustive future-proofness unconfirmed** |
| H0STASP0 has 59 columns with requested depth ranges | **CONFIRMED** |
| ANTC_CNPR matters for auction interpretation | **YES; retain separately, do not synthesize spread** |
| H0NXCNT0 can share KRX parser unchanged | **NO: shape same 46, field 21 semantic id differs** |
| HDFSCNT0 can share KR 46-field parser | **NO: current official is 25 fields; legacy official semantic list is 26** |
| both-side-empty book is officially proven normal | **UNCONFIRMED** |
| flag=1 market quote/trade is expected normal path | **not shown in official legacy dispatch; encrypted account notices are the proven flag=1 path** |

## 8. Implementation recommendation

1. Keep one envelope splitter (`flag|TR_ID|count|payload`), then dispatch by **TR_ID + expected field count/schema version**.
2. KRX H0STCNT0 = 46; NXT H0NXCNT0 = 46 but venue-specific field-21 semantics; H0STASP0 = 59; HDFSCNT0 = current 25.
3. Parse raw text first; validate count before indexing.
4. Zero padding may mean absent depth; **negative numeric liquidity/price = malformed**, not absence.
5. Preserve raw packet and provider schema id/version in evidence so a KIS field-layout change becomes CONFLICTED/UNSUPPORTED, not shifted data.
6. Add a startup/self-test that compares our hard-coded column vector to a pinned official-source fixture; do not let indexes drift silently.

## 9. Research limits / unresolved facts

- I found no official current exhaustive value table for NXT `CNTG_CLS_CODE`.
- I found no official captured H0STASP0 frame proving both sides all-zero in auction/VI.
- KIS current repo documents the generic encrypted flag but the concrete official legacy dispatcher only demonstrates encrypted account notices; market-data flag=1 behavior is therefore not asserted as impossible, only unsupported by our current evidence.
- HDFSCNT0 current-vs-legacy field-count drift must be settled by a real socket capture before we support both variants in production.
