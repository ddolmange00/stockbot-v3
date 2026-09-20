from __future__ import annotations
import json
from collections import Counter
from pathlib import Path
ROOT=Path(__file__).resolve().parent
CAND=ROOT/'output/candidates/US_INTRADAY_2026-09-16.json'
RICH=ROOT/'output/runs/2026-09-17/research_records.json'
OUT=ROOT/'output/research_gate_shadow_v1.json'

def valid_external(x):
    r=x.get('research') or {}
    return r.get('ticker')==x['symbol'] and r.get('price_currency')=='USD'

def route(c, ext, sec8k):
    r=(ext or {}).get('research') or {}; reasons=[]
    if c['symbol'] in sec8k: reasons.append('SEC_8K_EVENT')
    if ext and valid_external(ext):
        s=r.get('eps_surprise_pct')
        if s is not None and abs(s)>=15: reasons.append('EARNINGS_SURPRISE_ABS15')
        sent=r.get('sentiment')
        if sent is not None and abs(sent)>=.35: reasons.append('NEWS_SENTIMENT_ABS035')
        px,tgt=r.get('price'),r.get('price_target')
        if px and tgt and abs(tgt/px-1)>=.20: reasons.append('ANALYST_TARGET_GAP_ABS20')
    # v1 deliberately does NOT fabricate revision/financial-trend/news-cause from snapshots.
    if len(reasons)>=2: lane='DEEP_RESEARCH'
    elif reasons: lane='LIGHT_RESEARCH'
    else: lane='NO_RESEARCH'
    return {'symbol':c['symbol'],'lane':lane,'reasons':reasons,
            'external_status':'VALID' if ext and valid_external(ext) else ('MISMATCH_OR_NULL' if ext else 'UNKNOWN'),
            'execution_authorized':False}
def main():
    doc=json.loads(CAND.read_text(encoding='utf-8')); rich=json.loads(RICH.read_text(encoding='utf-8'))
    ext={x['symbol']:x for x in rich['records'] if x.get('research')}
    sec8k={x['symbol'] for x in doc.get('provenance',{}).get('sec_8k_event',{}).get('rows',[])}
    rows=[route(c,ext.get(c['symbol']),sec8k) for c in doc['candidates']]
    lanes=Counter(x['lane'] for x in rows); reasons=Counter(r for x in rows for r in x['reasons'])
    status=Counter(x['external_status'] for x in rows)
    out={'schema_version':'research_gate_shadow.v1','mode':'SHADOW_RESEARCH_ONLY',
         'input_candidates':len(rows),'trading_candidates_preserved':len(rows),
         'lane_counts':dict(lanes),'trigger_counts':dict(reasons),'external_status_counts':dict(status),
         'axes_status':{'earnings_surprise':'WIRED_SNAPSHOT','analyst_target':'WIRED_SNAPSHOT_NOT_REVISION',
                        'news_sentiment':'WIRED_SNAPSHOT_NOT_CAUSE','analyst_revision':'PENDING_DURABLE_SNAPSHOTS',
                        'financial_trend':'DEEP_ONLY_PENDING','news_catalyst_meaning':'DEEP_ONLY_PENDING'},
         'rules':{'fixed_top_n':False,'unknown_is_zero':False,'research_failure_blocks_trade':False},'rows':rows}
    OUT.write_text(json.dumps(out,ensure_ascii=False,indent=2),encoding='utf-8')
    assert len(rows)==839 and out['trading_candidates_preserved']==839
    assert all(x['lane'] in {'NO_RESEARCH','LIGHT_RESEARCH','DEEP_RESEARCH'} for x in rows)
    print(json.dumps({k:v for k,v in out.items() if k!='rows'},ensure_ascii=False))
if __name__=='__main__': main()
