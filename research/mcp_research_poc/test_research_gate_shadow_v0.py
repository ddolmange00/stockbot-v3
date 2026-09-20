import json
from pathlib import Path
import research_gate_shadow_v0 as gate

def test_shadow_preserves_all_candidates(tmp_path):
    doc=json.loads(gate.CAND.read_text(encoding='utf-8'))
    sec=doc.get('provenance',{}).get('sec_8k_event',{})
    events={x['symbol'] for x in sec.get('rows',[]) if x.get('symbol')}
    out=[gate.route(x,events) for x in doc['candidates']]
    assert len(out)==839
    assert all(x['trading_candidate_preserved'] for x in out)
    assert all(x['execution_authorized'] is False for x in out)

def test_missing_external_data_is_unknown_not_zero():
    row={'symbol':'TEST','rank':1}
    out=gate.route(row,set())
    assert out['research_lane']=='NO_RESEARCH'
    assert 'earnings_revision' in out['external_triggers_unknown']
    assert out['research_triggers']==[]

def test_8k_routes_research_without_trade_filter():
    row={'symbol':'TEST','rank':99}
    out=gate.route(row,{'TEST'})
    assert out['research_lane']=='LIGHT_RESEARCH'
    assert out['trading_candidate_preserved'] is True

