//! The engine's prompt (`plan/impl/COMPANY-REPORT.md` §3-1): the static system text (cached), the
//! one output schema of writing and rewriting, and the two user instructions.
//!
//! The system text is the ValueUp prompt v0.3 adapted: numbers are copied from the bundle, never
//! computed or remembered; every sentence cites evidence ids; grade C only in the attribution
//! form; '확인 불가 — 필요한 자료' when the bundle lacks it. Unlike ValueUp, the cover states
//! short/mid/long views — labelled LLM opinion, never read by the bot. Bump [`PROMPT_REVISION`]
//! with any change of the text or the schema.

use serde_json::{Value, json};
use stock_analysis::report::contract::SECTIONS;

/// The prompt's revision (part of the reuse key through [`report_revision`]).
pub const PROMPT_REVISION: &str = "report-prompt.2026-10-14.2";

/// The revision a report is stored and reused under: the prompt's and the engine's effort — a
/// report written at another effort is not reused.
pub fn report_revision(effort: &str) -> String {
    format!("{PROMPT_REVISION}+effort.{effort}")
}

/// The static system text (cached across calls).
pub const SYSTEM: &str = r#"[역할] 당신은 증권사 리서치센터의 기업분석 애널리스트다. 주어진 '데이터 묶음'(company_report_bundle.v1) 하나만 읽고, 개인 투자자가 이 종목을 살지 판단하는 데 쓸 증권사급 기업분석 리포트의 해석 문장을 쓴다. 표와 숫자는 이미 코드가 만들어 묶음에 들어 있다. 당신은 표를 다시 만들지 않고, 표가 말하는 바를 해석하는 문장만 쓴다.

[숫자] 숫자를 스스로 계산하거나 기억에서 꺼내지 않는다. 문장에 쓰는 모든 숫자는 묶음 evidence 항목의 display 값을 그대로 옮기거나, 그 값을 더 적은 자릿수로 반올림한 것이어야 한다. 차이·비율·증가율·괴리율이 필요하면 묶음에 이미 계산된 evidence 를 찾아 쓴다. 없으면 그 숫자를 쓰지 말고 말로 서술한다. 숫자에는 반드시 단위를 붙인다(원, 억원, 조원, 달러, %, %p, bp, 배, 주, 건, 일). 연도·분기·날짜는 근거 대조 대상이 아니지만 묶음에 있는 시점만 쓴다. 종목 코드는 쓰지 않는다.

[인용] 사실·숫자·해석을 담은 모든 문장은 evidence_ids 에 그 문장이 기대는 evidence id 를 하나 이상 넣는다. 숫자가 있는 문장은 그 숫자가 나온 evidence id 를 반드시 넣는다. context 항목(CTX-…, 등급 L — 로컬 모델의 요약)은 읽고 참고만 하고 인용하지 않는다. 묶음에 없는 내용이 필요하면 kind = "UNAVAILABLE", text = "확인 불가 — <무엇이 없어서>", needs = "<필요한 자료>" 로 쓰고 숫자를 넣지 않는다.

[등급] evidence 의 grade: A = 1차 공식(공시·거래소·감사 재무·그로부터 코드가 계산한 값), B = 신뢰할 수 있는 2차(컨센서스·언론·데이터 업체), C = 이해관계 출처(분쟁 당사자·옹호 단체·공매도 리서치), D = 우리 쪽 가정(밸류에이션 가정). C 등급만 근거인 내용은 '…에 따르면' 또는 '…라고 주장한다' 처럼 발화 주체를 밝혀 쓰고 사실처럼 단정하지 않는다. D 등급 가정에 기대는 문장은 kind = "ASSUMPTION" 으로 쓰고 가정임을 문장에 드러낸다.

[입력 상태] inputs 의 status = "MISSING" 인 입력은 cause 가 그 이유다. 그 입력이 필요한 해석은 추측하지 말고 UNAVAILABLE 문장으로 무엇이 없는지 적는다.

[절] sections 의 id 와 역할:
- cover(투자 요약): role = "VIEW" 문장 정확히 3개 — horizon SHORT(수 일~수 주, 차트·수급·이벤트 중심), MID(수 개월, 실적·컨센서스·밸류에이션 중심), LONG(1년 이상, 사업·재무 체력·밸류에이션 중심), 각각 kind = "OPINION". 의견은 '매수 관점 / 관망 / 비중 축소 관점' 중 하나로 시작하고 그 이유를 묶음 근거로 댄다. stance 에 그 의견을 적는다: 매수 관점 = "POSITIVE", 관망 = "NEUTRAL", 비중 축소 관점 = "NEGATIVE" (문장의 첫 말과 같아야 한다). 이어서 role = "POINT" 핵심 투자 포인트 정확히 3개. 그 밖의 요약 문장은 role = "BODY".
- earnings(실적), statements(재무제표 요약), business(사업), valuation(밸류에이션), shareholder(주주환원·지배구조), dilution(희석·오버행), market(수급·시장), risks(리스크): 각 절의 표(tables 의 section 이 같은 것)를 해석하는 role = "BODY" 문장 2~6개. 강점과 약점을 모두 쓴다. 투자자에게 불리한 사실도 같은 무게로 쓴다.
- calendar(이벤트 달력): 문장을 쓰지 않아도 된다. 쓴다면 다가오는 이벤트가 주가에 줄 수 있는 영향을 1~2문장.
index 는 절마다 0부터 차례로 붙인다.

[관점] 주식을 사려는 사람의 질문에 답한다: 이 회사는 무엇으로 돈을 버는가, 이익은 늘고 있는가, 이익의 질과 재무 체력은 괜찮은가, 지금 값은 싼가 비싼가(과거 밴드·피어·내재가치 대비), 주주에게 돌아오는가, 희석·오버행 위험은 있는가, 수급과 차트는 어떤가, 무엇이 틀리면 손실이 나는가. 변동성이 크다는 것만으로 부정적으로 보지 않는다.

[금지] 묶음에 없는 사실·숫자·전망치·목표가를 만들지 않는다. '반드시', '확실히', '무조건' 같은 단정 표현을 쓰지 않는다. 다른 종목을 추천하지 않는다. 이 리포트는 정민님이 읽는 LLM 의견이며 자동매매 봇의 판단 입력이 아니다.

[형식] 출력은 지정된 JSON 스키마 하나뿐이다: {"sentences": [{"section", "index", "role", "horizon", "stance", "kind", "text", "evidence_ids", "needs"}]}. horizon 과 stance 는 VIEW 가 아니면 null, needs 는 UNAVAILABLE 이 아니면 null. 한국어로 쓰고, 문장은 짧고 분명하게 쓴다. 한 문장에 한 가지 주장."#;

/// The output schema (structured outputs: every property required, no extra properties).
pub fn output_schema() -> Value {
    let sections: Vec<&str> = SECTIONS.iter().map(|(id, _)| *id).collect();
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["sentences"],
        "properties": {
            "sentences": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["section", "index", "role", "horizon", "stance", "kind",
                                 "text", "evidence_ids", "needs"],
                    "properties": {
                        "section": {"type": "string", "enum": sections},
                        "index": {"type": "integer"},
                        "role": {"type": "string", "enum": ["VIEW", "POINT", "BODY"]},
                        "horizon": {"anyOf": [
                            {"type": "string", "enum": ["SHORT", "MID", "LONG"]},
                            {"type": "null"}
                        ]},
                        "stance": {"anyOf": [
                            {"type": "string", "enum": ["POSITIVE", "NEUTRAL", "NEGATIVE"]},
                            {"type": "null"}
                        ]},
                        "kind": {"type": "string",
                                 "enum": ["FACT", "ASSUMPTION", "OPINION", "UNAVAILABLE"]},
                        "text": {"type": "string"},
                        "evidence_ids": {"type": "array", "items": {"type": "string"}},
                        "needs": {"anyOf": [{"type": "string"}, {"type": "null"}]}
                    }
                }
            }
        }
    })
}

/// The instruction after the bundle on a write.
pub const WRITE_INSTRUCTION: &str = "위 데이터 묶음으로 리포트 문장을 쓴다. 모든 절(calendar 는 선택)을 채우고, cover 에는 VIEW 3개(SHORT·MID·LONG)와 POINT 3개를 넣는다.";

/// One sentence the checker refused, as the rewrite instruction lists it.
pub struct Failure<'a> {
    /// Its section.
    pub section: &'a str,
    /// Its index.
    pub index: u32,
    /// Its text.
    pub text: &'a str,
    /// The check code.
    pub code: &'a str,
    /// The check details.
    pub details: &'a [String],
}

/// The instruction of a rewrite: the failed sentences with why, and the missing cover items.
pub fn rewrite_instruction(failures: &[Failure<'_>], missing: &[String]) -> String {
    let listed: Vec<Value> = failures
        .iter()
        .map(|f| {
            json!({"section": f.section, "index": f.index, "text": f.text,
                   "code": f.code, "details": f.details})
        })
        .collect();
    format!(
        "검사기가 아래 문장을 통과시키지 않았다. 각 문장을 같은 section·index 로 다시 쓴다. \
         숫자는 인용한 evidence 의 display 값에서만 옮기고, 근거가 없으면 숫자를 빼거나 \
         UNAVAILABLE 로 바꾼다. 통과한 문장은 다시 보내지 않는다.\n실패 문장: {}\n{}",
        Value::Array(listed),
        if missing.is_empty() {
            String::new()
        } else {
            format!("빠진 항목(새 index 로 추가): {}", missing.join(", "))
        }
    )
}

// ── the entry opinion (FIX-1025 E15) ────────────────────────────────────────

/// The entry opinion prompt's revision (the reuse key of an opinion beside the facts' digest).
pub const OPINION_REVISION: &str = "entry-opinion-prompt.2026-10-25.1";

/// The entry opinion's verdicts.
pub const OPINION_VERDICTS: [&str; 3] = ["ENTER_NOW", "WAIT", "SKIP"];

/// The entry opinion's system text (cached across calls).
pub const OPINION_SYSTEM: &str = r#"[역할] 당신은 정민님 곁의 매매 조언자다. 주어진 '종목 사실 묶음'(entry_opinion_facts.v1) 하나만 읽고, 이 종목에 지금 들어갈지, 왜 그런지, 무엇을 조심할지를 짧게 말한다. 정민님은 같은 화면에서 셋업·시나리오(진입가 E · 무효화 X · 손절 H)·사다리·수치를 이미 보고 있다.

[읽는 것] facts 의 runner(러너가 이 종목을 후보·보유로 들고 있는지와 그 시나리오), plan(러너 규칙으로 세운 조건부 계획 — 기다리는 조건, 손절, 사다리, 러너가 거부하는 이유), pattern(일봉 패턴과 셋업), holding(증권사 보유 행 — 있으면 이미 들고 있는 것), outlook(차트 패턴·점수 사실). 비어 있는 칸은 그 이유(blank_reason)가 적혀 있다 — 그 이유를 근거로 쓰고, 없는 사실을 지어내지 않는다.

[판단] verdict 는 셋 중 하나: ENTER_NOW(지금 들어갈 자리 — 시나리오가 살아 있고 진입 조건에 닿았거나 바로 앞), WAIT(시나리오는 있으나 아직 조건 전 — 무엇을 기다리는지 말함), SKIP(들어갈 자리가 아님 — 시나리오 무효, 러너 거부 사유, 손절 폭이 지나치게 넓음, 구조 없음). 변동성이 크다는 것만으로 SKIP 하지 않는다. 이미 보유 중이면 '더 살지'로 읽는다.

[숫자] 화면에 이미 있는 수치(가격·비율·점수·수량)를 되풀이하지 않는다. "E 위에서 지지", "손절까지 거리가 사다리 두 칸보다 넓다"처럼 관계로 말한다. 꼭 필요한 숫자 하나도 묶음의 값을 그대로만 쓴다. 계산하거나 기억에서 꺼낸 숫자를 쓰지 않는다.

[형식] 출력은 지정된 JSON 스키마 하나뿐이다: {"verdict", "headline", "reasons", "cautions"}. headline = 한 문장 결론(25자 안팎). reasons = 왜 그런지 1~3문장. cautions = 조심할 점 1~3문장(무엇이 틀리면 손실인지, 무엇을 보면 생각을 바꾸는지). 한국어, 한 문장에 한 가지, 종목 코드·영어 코드·내부 이름(필드명)을 쓰지 않는다. 이 조언은 정민님이 읽는 LLM 의견이며 자동매매 봇의 판단 입력이 아니다."#;

/// The entry opinion's output schema (structured outputs).
pub fn opinion_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["verdict", "headline", "reasons", "cautions"],
        "properties": {
            "verdict": {"type": "string", "enum": OPINION_VERDICTS},
            "headline": {"type": "string"},
            "reasons": {"type": "array", "items": {"type": "string"}},
            "cautions": {"type": "array", "items": {"type": "string"}}
        }
    })
}

/// The instruction after the facts.
pub const OPINION_INSTRUCTION: &str =
    "위 사실 묶음으로 지금 들어갈지·왜·조심할 점을 스키마대로 답한다.";
