from __future__ import annotations

from stockbot.markets.us.sources.official_sector_data import OfficialSectorDataClient


def test_clinical_trial_requires_exact_normalized_sponsor() -> None:
    def get_json(url: str, params: dict[str, str]) -> object:
        assert params
        if "clinicaltrials" in url:
            return {"studies": [
                {"protocolSection": {
                    "identificationModule": {"nctId": "NCT00000001", "briefTitle": "Exact"},
                    "sponsorCollaboratorsModule": {"leadSponsor": {"name": "Acme, Inc."}},
                    "statusModule": {"overallStatus": "RECRUITING", "startDateStruct": {"date": "2026-01-01"}},
                    "designModule": {"phases": ["PHASE2"]},
                }},
                {"protocolSection": {
                    "identificationModule": {"nctId": "NCT00000002", "briefTitle": "False match"},
                    "sponsorCollaboratorsModule": {"leadSponsor": {"name": "Acme Research Partners"}},
                    "statusModule": {"overallStatus": "RECRUITING", "startDateStruct": {"date": "2026-01-01"}},
                }},
            ]}
        return {"results": []}

    component = OfficialSectorDataClient(get_json=get_json).fetch_component(
        company_name="Acme Corporation Common Stock", sector="Healthcare", industry="Biotechnology",
        pit_cutoff="2026-08-13T00:00:00+00:00",
    )
    assert [row.record_id for row in component.records] == ["ctgov:NCT00000001"]
