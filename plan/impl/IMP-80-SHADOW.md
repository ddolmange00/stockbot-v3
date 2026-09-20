# IMP-80-SHADOW — SHADOW REALISM / LIVE-DRY 구현 사양

## 목적

Shadow를 가짜 체결 게임이 아니라 실전과 같은 판단·주문경로를 타되 broker write만 차단된 production-shaped environment로 만든다.

## 1. ExecutionMode

    Replay
    Shadow
    LiveDryRun
    LimitedLive
    ProductionLive

broker submit 조건은 execd 내부 단일 함수:

    fn may_submit(ctx: &ExecutionContext) -> Result<(), ExecutionDeny> {
        require_mode_at_least_limited_live(ctx.mode)?;
        require_enable_trading(ctx.config)?;
        require_confirm_live(ctx.config)?;
        require_valid_approval(ctx.approval)?;
        Ok(())
    }

Shadow/LiveDryRun에서는 절대 broker submit side effect를 호출하지 않는다.

## 2. 같은 경로

Shadow도:

    OrderIntent
      -> execd receive
      -> validate IPC
      -> preflight
      -> idempotency
      -> would-submit record
      -> simulated fill adapter
      -> FillEvent
      -> position mutation

Live는 simulated fill adapter만 broker adapter로 대체.

## 3. FillModel trait

    pub trait FillModel {
        fn evaluate(
            &self,
            intent: &ValidatedOrderIntent,
            market: &MarketPath,
            ctx: &FillContext,
        ) -> FillOutcome;
    }

구현:
- IdealFillModel
- RealisticFillModel
- StressedFillModel

## 4. MARKET

Realistic:
- decision latency
- submit latency
- bid/ask
- quantity vs available size proxy
- spread
- slippage
- fee/tax

예:

    effective_price =
        side.apply_spread(mid, spread)
        + impact_model(qty, volume, volatility)
        + latency_move

price는 최종적으로 tick rounding.

## 5. LIMIT

절대:

    if low <= limit <= high { filled = true }

만으로 하지 않는다.

quote/orderbook 있는 경우:
- first executable time
- displayed/available liquidity proxy
- queue uncertainty
- partial fill
- price moves away

quote 없는 역사:
- precision tier 낮춤
- no-fill / partial / adverse-selection arm
- "EXACT" 금지

## 6. auction/halt

- auction price data 없으면 regular book fill 사용 금지
- VI/HALT/price lock 중 불가능 fill 생성 금지
- reopen 정책 명시
- close auction과 daily close price 동일 취급 금지

## 7. TIF

FillModel도 DAY/GTC/IOC/FOK/strategy expiry를 알아야 한다.

IOC:
- immediate executable qty만
- remainder cancelled

FOK:
- full qty available하지 않으면 0 fill

DAY:
- session end expiry

## 8. fill calibration

live-dry 또는 micro-live 관측:

    intent features
    quote path
    predicted fill probability
    actual fill/no-fill
    partial ratio
    latency
    realized spread/slippage

calibration:
- Brier
- reliability bins
- latency error
- no-fill rate
- adverse selection

fill model NOT_READY면 전략 alpha가 좋아도 live promotion 금지.

## 9. 3-arm outcome

같은 OrderIntent id에 child simulation ids:

    IDEAL
    REALISTIC
    STRESSED

Decision Quality와 Execution Quality를 분리.

전략 승격 headline은 REALISTIC/STRESSED.

## 10. Live-Dry broker adapter

실 broker:
- auth
- balance/read
- open orders
- fills
- quote where available
- payload build
- preflight
- would-submit
- reconcile

실제 submit endpoint 호출 직전 side-effect gate가 차단.

payload hash를 저장해 나중에 live payload와 비교 가능.

## 11. broker error dry fixture

- rate limit
- auth fail
- ambiguous submit simulated
- cancel timeout
- delayed ack

LiveDryRun에서도 reconcile state machine은 실제와 동일하게 테스트.

## 12. Shadow divergence

old Python vs Rust:
- same input tape
- decision hash
- intent hash
- why-not
- package pin

차이가 나면:
- EXPECTED_ADAPTER_DIFF
- KNOWN_LEGACY_BUG
- RUST_BUG
- SPEC_CONFLICT

사유 없는 divergence 0.

## 13. shadow result schema

    ShadowTradeResult {
      decision_id,
      intent_id,
      arm,
      fill_model_version,
      cost_model_version,
      filled_qty,
      avg_fill,
      fees,
      pnl,
      mfe,
      mae,
      precision_tier,
      evidence_refs,
    }

## Acceptance

- MARKET cost fixture
- LIMIT no-touch/no-fill/partial
- auction/halt
- TIF
- latency
- fee/tax
- old-vs-new decision parity
- KR/US E2E
- live-dry would-submit payload
- realistic fill calibration threshold
- broker write count = 0 in Shadow/LiveDryRun

## 금지

- Shadow 별도 strategy logic
- touch=fill
- daily OHLC로 exact intraday fill 주장
- broker submit mock 때문에 preflight/reconcile 생략
- ideal P&L을 live promotion 기준으로 사용
