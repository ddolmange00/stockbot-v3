"""Definitions shared by the official provider and explanation-only economic reader."""
from __future__ import annotations

from dataclasses import dataclass


@dataclass(frozen=True)
class MacroActualDefinition:
    series_id: str
    calculation: str
    unit: str
    dimension: str
    label: str
    definition_url: str


BLS_ACTUAL_DEFINITIONS = {
    "CPI": MacroActualDefinition("CUSR0000SA0", "MOM_PERCENT", "%", "CONSUMER_PRICES", "소비자물가 월간 변화율", "https://www.bls.gov/opub/hom/cpi/concepts.htm"),
    "CORE_CPI": MacroActualDefinition("CUSR0000SA0L1E", "MOM_PERCENT", "%", "CONSUMER_PRICES", "식품·에너지 제외 소비자물가 월간 변화율", "https://www.bls.gov/opub/hom/cpi/concepts.htm"),
    "PPI": MacroActualDefinition("WPSFD4", "MOM_PERCENT", "%", "PRODUCER_PRICES", "최종수요 생산자물가 월간 변화율", "https://www.bls.gov/ppi/overview.htm"),
    "NFP": MacroActualDefinition("CES0000000001", "MOM_CHANGE", "천명", "PAYROLL_EMPLOYMENT", "비농업 급여 일자리 월간 증감", "https://www.bls.gov/news.release/empsit.tn.htm"),
}


@dataclass(frozen=True)
class MacroLaborDefinition:
    series_id: str
    unit: str
    change_unit: str
    change_calculation: str
    survey: str
    label: str
    definition_url: str


BLS_LABOR_DEFINITIONS = {
    "UNEMPLOYMENT_RATE": MacroLaborDefinition("LNS14000000", "%", "%p", "DIFFERENCE", "CPS", "실업률", "https://www.bls.gov/news.release/empsit.tn.htm"),
    "PARTICIPATION_RATE": MacroLaborDefinition("LNS11300000", "%", "%p", "DIFFERENCE", "CPS", "경제활동참가율", "https://www.bls.gov/news.release/empsit.tn.htm"),
    "HOURLY_EARNINGS": MacroLaborDefinition("CES0500000003", "USD/시간", "%", "MOM_PERCENT", "CES", "민간 전체 근로자 평균 시간당 보수", "https://fred.stlouisfed.org/series/CES0500000003"),
    "WEEKLY_HOURS": MacroLaborDefinition("CES0500000002", "시간", "시간", "DIFFERENCE", "CES", "민간 전체 근로자 평균 주당 노동시간", "https://fred.stlouisfed.org/series/AWHAETP"),
}

# These fields belong to the same capture as the actual value; schedule-only arrivals cannot
# supply a new basis to an older measurement. Missing fields remain None in the receipt.
ACTUAL_RECEIPT_FIELDS = (
    "event_id", "kind", "country", "actual", "unit", "data_period", "released_at_utc",
    "actual_source", "actual_series_id", "actual_calculation", "actual_basis",
    "actual_previous_current_series", "actual_previous_period",
)
