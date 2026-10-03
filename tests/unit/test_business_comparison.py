from __future__ import annotations

import copy
from dataclasses import replace

import pytest

from stockbot.analysis.business_comparison import (
    build_business_comparison,
    valid_business_comparison,
)
from stockbot.analysis.company_decision_packet import build_company_decision_packet
from stockbot.analysis.company_macro_context import build_company_macro_context
from stockbot.analysis.company_research_advisor import build_company_research_facts
from stockbot.markets.us.sources.sec_research import extract_segment_records
from stockbot.shared.contracts.us_research import UsResearchRecord
from tests.unit.test_company_macro_context import _company, _inputs
from tests.unit.test_sec_research import _document, _fact, _filing


def _source_document(current='120', prior='100', *, prior_start='2025-01-01', prior_end='2025-03-31', namespace='urn:fixture:products'):
    document = _document(_fact(current, id='current')).decode()
    document = document.replace('<body>', f'<body xmlns:us-gaap="urn:fixture:gaap" xmlns:test="{namespace}" xmlns:country="urn:fixture:country">')
    begin = document.index('<xbrli:context')
    end = document.index('</xbrli:context>') + len('</xbrli:context>')
    prior_context = document[begin:end].replace('id="C1"', 'id="C2"').replace('2026-01-01', prior_start).replace('2026-03-31', prior_end)
    document = document.replace('</body>', prior_context + _fact(prior, id='prior', contextRef='C2') + '</body>')
    return document.encode()


def _rows(*args, **kwargs):
    return extract_segment_records(_source_document(*args, **kwargs), _filing())


def _analysis(rows):
    analysis = _company()
    snapshot = analysis.us_research
    component = replace(snapshot.components[0], records=tuple(rows))
    return replace(analysis, us_research=replace(snapshot, components=(component,)))


def test_actual_inline_source_names_and_hand_calculated_yoy_survive_typed_roundtrip():
    rows = _rows()
    assert len(rows) == 2
    for row in rows:
        assert UsResearchRecord.from_dict(row.to_dict()).to_dict() == row.to_dict()
        assert row.xbrl_evidence.to_dict()['qname_resolution']['concept'] == '{urn:fixture:gaap}Revenue'
    result = build_business_comparison(_analysis(rows))
    assert result['status'] == 'PARTIAL_REPORTED_COMPARISONS'
    [comparison] = result['rows']
    assert (comparison['current_value'], comparison['prior_value'], comparison['change'], comparison['yoy_pct']) == (120, 100, 20, 20)
    assert comparison['current_record_ids'] == [rows[0].record_id]
    assert comparison['prior_record_ids'] == [rows[1].record_id]
    assert result['source_inputs']['component']['records'] == [row.to_dict() for row in rows]
    assert valid_business_comparison(result)
    assert result['authority'] == 'EXPLANATION_ONLY' and result['trade_weight'] == 0


@pytest.mark.parametrize(('current', 'prior', 'change', 'pct', 'reason'), [
    ('0', '100', -100, -100, None), ('120', '0', 120, None, 'NONPOSITIVE_PRIOR_DENOMINATOR'),
    ('120', '-100', 220, None, 'NONPOSITIVE_PRIOR_DENOMINATOR'),
    ('1' + '0' * 308, '0.' + '0' * 307 + '1', 1e308, None, 'NONFINITE_PERCENT_CHANGE'),
])
def test_zero_negative_base_and_overflow_are_not_normalized_or_finite_percent(current, prior, change, pct, reason):
    result = build_business_comparison(_analysis(_rows(current, prior)))
    [row] = result['rows']
    assert row['change'] == change and row['yoy_pct'] == pct and row['yoy_blank_reason'] == reason


def test_quarter_and_ytd_different_boundaries_and_units_never_supply_each_others_denominator():
    original = _rows()
    longer = _rows(prior_start='2025-01-01', prior_end='2025-06-30')[1]
    result = build_business_comparison(_analysis([original[0], longer]))
    assert result['status'] == 'NOT_READY'
    assert all(row['reason'] == 'EXACT_PRIOR_INTERVAL_MISSING' for row in result['rows'])
    euro = replace(original[1], xbrl_evidence=replace(original[1].xbrl_evidence,
        unit_measures=('{http://www.xbrl.org/2003/iso4217}EUR',)),
        metrics=tuple(replace(m, unit='EUR') if m.key == 'value' else m for m in original[1].metrics))
    result = build_business_comparison(_analysis([original[0], euro]))
    assert result['status'] == 'NOT_READY' and len(result['rows']) == 2


def test_equal_lexical_prefix_in_different_namespace_is_not_the_same_business():
    original = _rows()
    unrelated = _rows(namespace='urn:fixture:other-company-taxonomy')[1]
    result = build_business_comparison(_analysis([original[0], unrelated]))
    assert len(result['rows']) == 2 and all(row['yoy_pct'] is None for row in result['rows'])


def test_different_prefix_same_source_namespace_and_leap_day_prior_boundary_are_comparable():
    current = _rows()[0]
    renamed = _source_document().decode().replace('xmlns:test=', 'xmlns:renamed=').replace('test:', 'renamed:')
    prior = extract_segment_records(renamed.encode(), _filing())[1]
    assert build_business_comparison(_analysis([current, prior]))['rows'][0]['yoy_pct'] == 20
    leap = _source_document(prior_start='2023-01-01', prior_end='2023-02-28').decode()
    leap = leap.replace('2026-01-01', '2024-01-01').replace('2026-03-31', '2024-02-29')
    result = build_business_comparison(_analysis(extract_segment_records(leap.encode(), _filing())))
    assert result['rows'][0]['prior_interval'] == ['2023-01-01', '2023-02-28']
    assert result['rows'][0]['yoy_pct'] == 20


def test_conflicting_retained_reports_and_unusable_current_do_not_pick_a_convenient_older_value():
    rows = _rows()
    correction = _rows(current='130')[0]
    result = build_business_comparison(_analysis([*rows, correction]))
    assert result['rows'][0]['reason'] == 'CONFLICTING_REPORTS_REQUIRE_REVISION_POLICY'
    unusable = replace(rows[0], xbrl_evidence=replace(rows[0].xbrl_evidence,
        value_status='NOT_READY', exclusion_reason='fixture decoding rejected', decoded_value=None),
        metrics=tuple(m for m in rows[0].metrics if m.key != 'value'))
    result = build_business_comparison(_analysis([unusable, rows[1]]))
    assert result['rows'][0]['current_value'] is None
    assert result['rows'][0]['reason'] == 'RETAINED_INTERVAL_HAS_UNUSABLE_OBSERVATION'


def test_original_legacy_missing_names_stale_source_and_future_metadata_are_explicit_unknown():
    legacy = extract_segment_records(_document(_fact()), _filing())
    assert 'qname_resolution' not in legacy[0].xbrl_evidence.to_dict()
    assert UsResearchRecord.from_dict(legacy[0].to_dict()).to_dict() == legacy[0].to_dict()
    assert build_business_comparison(_analysis(legacy))['dispositions'][0]['reason'] == 'QNAME_SOURCE_DECLARATIONS_NOT_CAPTURED'
    analysis = _analysis(_rows())
    snapshot = analysis.us_research
    for component in (replace(snapshot.components[0], health='STALE'),
                      replace(snapshot.components[0], as_of='2026-09-01T00:00:00Z')):
        result = build_business_comparison(replace(analysis, us_research=replace(snapshot, components=(component,))))
        assert result['status'] == 'NOT_READY' and result['coverage']['excluded_records'] == 2


def test_rehashed_arithmetic_and_qname_tampering_are_rejected_without_models_or_source_reads():
    result = build_business_comparison(_analysis(_rows()))
    for mutation in ('arithmetic', 'names'):
        bad = copy.deepcopy(result)
        if mutation == 'arithmetic':
            bad['rows'][0]['yoy_pct'] = 900
        else:
            bad['source_inputs']['component']['records'][0]['xbrl_evidence']['qname_resolution']['concept'] = '{urn:invented}Revenue'
        assert not valid_business_comparison(bad)


def test_actual_macro_research_and_packet_keep_business_evidence_without_granting_candidate_rights(tmp_path):
    analysis = _analysis(_rows())
    inputs = _inputs(tmp_path)
    review = build_company_macro_context(analysis, inputs)
    result = review['company_inputs']['business_comparison']
    assert result['rows'][0]['yoy_pct'] == 20
    assert review['candidate_status'] == 'NOT_EVALUATED_STRATEGY_JOIN_REQUIRED'
    assert review['company_effect_status'] == 'NOT_EVALUATED_EXPOSURES_REQUIRED'
    facts = build_company_research_facts(analysis, context={'macro_inputs': inputs})
    packet = build_company_decision_packet(analysis, context={'macro_inputs': inputs}, company_facts=facts)
    assert packet['macro_review']['company_inputs']['business_comparison'] == result
    tampered = copy.deepcopy(facts)
    table = tampered['company_macro_context']['company_inputs']['business_comparison']['rows']
    table['rows'][0][table['columns'].index('yoy_pct')] = 900
    with pytest.raises(ValueError, match='immutable company'):
        build_company_decision_packet(analysis, context={'macro_inputs': inputs}, company_facts=tampered)


def test_research_generation_cache_and_original_archive_keep_actual_business_inputs(tmp_path):
    import json

    from stockbot.analysis.analysis_artifact_history import captured_artifact_history
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from stockbot.analysis.company_research_advisor import (
        cached_company_macro_review,
        generate_company_research_advice,
    )
    from tests.unit.test_company_macro_context import _research_output, _retained_inputs

    analysis = _analysis(_rows())
    state = tmp_path / 'state'
    store = CompanyAnalysisStore(tmp_path / 'observe')
    store.save(analysis)
    inputs = _retained_inputs(state)
    pin = store.publication_pin(analysis, macro_inputs=inputs, macro_path=state/'macro_releases.sqlite3')
    args = {'state_dir': state, 'knowledge_root': tmp_path/'knowledge', 'publication_source': pin,
            'context': {'macro_inputs': inputs, 'macro_publication_source_requirement': pin.macro_requirement()},
            'generate_fn': _research_output}
    advice, hit = generate_company_research_advice(analysis, **args)
    assert not hit
    comparison = advice['macro_review']['company_inputs']['business_comparison']
    assert comparison['rows'][0]['yoy_pct'] == 20
    assert cached_company_macro_review(advice) == (advice['macro_review'], 'CAPTURED_RESEARCH_INPUT')
    rows = captured_artifact_history(state, 'US', analysis.identity.symbol, kind='COMPANY_RESEARCH')
    assert json.loads(rows[0]['document'])['macro_review']['company_inputs']['business_comparison'] == comparison
    repeat, hit = generate_company_research_advice(analysis, **args)
    assert hit and repeat == advice


def test_forty_retained_records_fit_without_truncating_comparisons_or_original_packet(tmp_path):
    import json

    from stockbot.analysis.business_comparison import _hash
    from stockbot.analysis.company_macro_context import project_company_macro_context

    records = [row for i in range(20) for row in _rows(namespace=f'urn:business:{i}')]
    analysis = _analysis(records)
    inputs = _inputs(tmp_path)
    original = build_company_macro_context(analysis, inputs)
    projected = project_company_macro_context(original)
    facts = build_company_research_facts(analysis, context={'macro_inputs': inputs})
    assert len(json.dumps(facts, ensure_ascii=False, separators=(',', ':')).encode()) <= 48_000
    assert facts['company_macro_context'] == projected
    compact = projected['company_inputs']['business_comparison']
    full = original['company_inputs']['business_comparison']

    def unpack(table):
        if isinstance(table, list):
            return table
        return [{**table.get('constants', {}), **dict(zip(table['columns'], row, strict=True))} for row in table['rows']]

    source_records = unpack(compact['source_records'])
    source_documents = unpack(compact['source_documents'])
    assert len(source_records) == len(records) == len(compact['dispositions']['rows']) == 40
    assert len(unpack(compact['rows'])) == len(full['rows']) == 20
    for retained, raw in zip(source_records, full['source_inputs']['component']['records'], strict=True):
        assert retained['record_id'] == raw['record_id'] and retained['record_sha256'] == _hash(raw)
        document = source_documents[retained['source_document_index']]
        assert document['source_url'] == raw['source_url']
        assert document['document_sha256'] == raw['xbrl_evidence']['document_sha256']
    for encoded, raw in zip(unpack(compact['rows']), full['rows'], strict=True):
        domain = compact['domains'][encoded.pop('domain_index')]
        encoded['domain'] = {**compact['domain_bases'][domain['base_index']], 'dimensions': domain['dimensions']}
        for key in ('current', 'prior'):
            encoded[f'{key}_record_ids'] = [source_records[i]['record_id'] for i in encoded.pop(f'{key}_record_indices')]
        encoded.update(selection=compact['selection'], comparison=compact['comparison'])
        assert encoded == raw
    assert projected['prompt_projection']['source_block_sha256'] == _hash(original)
    assert all('reaction_source_receipt' in factor for factor in original['factors'])
    assert all('reaction_source_receipt' not in factor for factor in projected['factors'])
    packet = build_company_decision_packet(analysis, context={'macro_inputs': inputs}, company_facts=facts)
    assert packet['macro_review'] == original
    # Ref tampering must fail even with unchanged comparable numeric values.
    for field in ('source_records', 'source_documents'):
        forged = copy.deepcopy(facts)
        table = forged['company_macro_context']['company_inputs']['business_comparison'][field]
        table['rows'][0][0] = 'forged-reference'
        with pytest.raises(ValueError, match='immutable company'):
            build_company_decision_packet(analysis, context={'macro_inputs': inputs}, company_facts=forged)
