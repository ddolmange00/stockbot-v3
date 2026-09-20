"""Research-only MCP intake. No broker imports, orders, or production writes."""
from __future__ import annotations
import argparse, csv, hashlib, io, json, math, os, re, uuid
from collections import Counter
from datetime import datetime, timezone
from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
POC = Path(__file__).resolve().parent
RUN = POC / 'output/runs/2026-09-17'
COLS = 'rp_entity_id ticker price price_currency change_1d_pct eps eps_estimate eps_currency fiscal_period fiscal_year reported_date eps_surprise_pct price_target target_high target_low target_median target_currency sentiment sentiment_direction market_cap market_cap_currency'.split()
NUMERIC = {'price','change_1d_pct','eps','eps_estimate','fiscal_year','eps_surprise_pct','price_target','target_high','target_low','target_median','sentiment','market_cap'}
def now(): return datetime.now(timezone.utc).isoformat()
def load(path): return json.loads(Path(path).read_text(encoding='utf-8'))
def digest(path): return hashlib.sha256(Path(path).read_bytes()).hexdigest()
def atomic(path, value):
    path = Path(path); path.parent.mkdir(parents=True, exist_ok=True)
    temp = path.with_name(path.name + '.' + uuid.uuid4().hex + '.tmp')
    with temp.open('w', encoding='utf-8', newline='') as f:
        f.write(json.dumps(value, ensure_ascii=False, allow_nan=False, indent=2)); f.flush(); os.fsync(f.fileno())
    os.replace(temp, path)
def validate_rows(obj, expected):
    columns = obj.get('columns', COLS); rows = obj.get('rows')
    if columns != COLS or not isinstance(rows, list) or len(rows) != expected:
        raise ValueError('Column schema or expected row count mismatch')
    if any(not isinstance(r,list) or len(r)!=len(COLS) for r in rows): raise ValueError('Row width mismatch')
    out = [dict(zip(COLS,r)) for r in rows]
    ids = [r['rp_entity_id'] for r in out]
    if len(set(ids)) != len(ids) or any(not re.fullmatch('[A-Za-z0-9]{6}', str(x)) for x in ids):
        raise ValueError('Duplicate or malformed entity IDs')
    for r in out:
        for k in NUMERIC:
            v = r[k]
            if v is not None and (isinstance(v,bool) or not isinstance(v,(int,float)) or not math.isfinite(v)):
                raise ValueError('Invalid numeric field: '+k)
        if r['price'] is not None and r['price'] <= 0: raise ValueError('Nonpositive price')
        if r['sentiment'] is not None and not -1 <= r['sentiment'] <= 1: raise ValueError('Sentiment range')
        if r['reported_date'] is not None: datetime.strptime(r['reported_date'],'%Y-%m-%d')
        if r['sentiment_direction'] not in ('UP','DOWN','NEUTRAL',None): raise ValueError('Direction')
    return out

def bootstrap():
    RUN.mkdir(parents=True, exist_ok=True)
    for name in ('rich_batches','entity_batches','receipts','input'): (RUN/name).mkdir(exist_ok=True)
    src = POC/'output/candidates/US_INTRADAY_2026-09-16.json'; original = load(src)
    snapshot = RUN/'input/candidates.json'
    if snapshot.exists() and digest(snapshot)!=digest(src): raise ValueError('Input changed')
    if not snapshot.exists(): snapshot.write_bytes(src.read_bytes())
    symbols = [r['symbol'] for r in original['candidates']]
    if len(symbols)!=839 or len(set(symbols))!=839: raise ValueError('839 unique candidates required')
    universe=ROOT/'data/us/observe/universe'; table={}; source_hashes={}
    for filename,key,mic in [('nasdaqlisted.txt','Symbol','XNAS'),('otherlisted.txt','ACT Symbol',None)]:
        path=universe/filename; source_hashes[filename]=digest(path)
        lines=[z for z in path.read_text(encoding='utf-8').splitlines() if z.strip()]
        for r in csv.DictReader(lines,delimiter='|'):
            s=r.get(key)
            if s not in symbols or r.get('Test Issue')!='N': continue
            exchange=mic or {'N':'XNYS','A':'XASE','P':'ARCX','Z':'XCBO','V':'IEXG'}.get(r.get('Exchange'))
            if not exchange: raise ValueError('Unknown exchange for '+s)
            table[s]={'symbol':s,'listing':exchange+':'+s,'name':r.get('Security Name'),'source_file':filename}
    if set(table)!=set(symbols): raise ValueError('Listing directory coverage mismatch')
    old={r['symbol']:r['listing'] for r in load(POC/'output/listing_map_input.json')}
    corrected=[table[s] for s in symbols]
    changes=[{'symbol':s,'previous':old[s],'corrected':table[s]['listing']} for s in symbols if old[s]!=table[s]['listing']]
    atomic(RUN/'input/listings_corrected.json',corrected)
    atomic(RUN/'input/provenance.json',{'input_sha256':digest(src),'listing_source_sha256':source_hashes,'listing_corrections':changes,'source_trading_date':original['trading_date'],'source_created_at':original['created_at_utc'],'source_expires_at':original['expires_at'],'snapshot_at':now()})
    return original,corrected

def commit(stage_name,expected):
    if Path(stage_name).name!=stage_name or not stage_name.endswith('.stage.json'): raise ValueError('Bad stage name')
    stage=RUN/'rich_batches'/stage_name; obj=load(stage); rows=validate_rows(obj,expected)
    name=stage_name.replace('.stage.json','.json'); target=RUN/'rich_batches'/name
    if target.exists() and load(target)!=rows: raise ValueError('Refuse conflicting batch overwrite')
    atomic(target,rows)
    reread=load(target)
    if reread!=rows: raise ValueError('Read-after-write mismatch')
    receipt={'batch_file':name,'row_count':len(rows),'entity_ids':[r['rp_entity_id'] for r in rows],
             'stored_sha256':digest(target),'stage_sha256':digest(stage),'persisted_at':now(),
             'source':obj.get('provider','Bigdata.com'),'tool':'bigdata_portfolio_tearsheet',
             'source_received_at':obj.get('source_received_at'),'market_as_of':obj.get('market_as_of'),
             'provenance':obj.get('provenance','Selected fields copied from a visible tool response; not raw HTTP bytes.')}
    atomic(RUN/'receipts'/name,receipt)
    return receipt

def price_status(symbol,r):
    if r is None: return 'NO_RICH_DATA'
    if r['ticker']!=symbol: return 'RETURNED_TICKER_MISMATCH'
    if r['price_currency']!='USD': return 'PRICE_CURRENCY_MISMATCH'
    if r['price'] is None: return 'PRICE_MISSING'
    return 'SYMBOL_CURRENCY_COMPATIBLE'

def audit():
    original,listings=bootstrap(); rich={}; receipts=[]; duplicates=[]
    for p in sorted((RUN/'receipts').glob('rich_*.json')):
        receipt=load(p); f=RUN/'rich_batches'/receipt['batch_file']; rows=load(f)
        if digest(f)!=receipt['stored_sha256'] or len(rows)!=receipt['row_count']: raise ValueError('Receipt mismatch')
        if {r['rp_entity_id'] for r in rows}!=set(receipt['entity_ids']): raise ValueError('ID receipt mismatch')
        for r in rows:
            eid=r['rp_entity_id']
            if eid in rich:
                duplicates.append(eid)
                if rich[eid]!=r: raise ValueError('Conflicting repeated entity '+eid)
            else: rich[eid]=r
        receipts.append(receipt)
    mappings={}; unresolved=set(); queried=set(); entity_receipts=[]
    for p in sorted((RUN/'entity_batches').glob('entity_*.json')):
        obj=load(p); resolved=obj['resolved']; nulls=obj.get('unresolved',[])
        if set(resolved)&set(nulls): raise ValueError('Resolved/null overlap')
        if len(resolved)+len(nulls)!=obj['input_count']: raise ValueError('Entity count mismatch')
        for listing,eid in resolved.items():
            if listing in mappings and mappings[listing]!=eid: raise ValueError('Conflicting entity mapping')
            mappings[listing]=eid
        unresolved.update(nulls); queried.update(resolved); queried.update(nulls)
        entity_receipts.append({'file':p.name,'sha256':digest(p),'input_count':obj['input_count'],'request_id':obj.get('request_id')})
    records=[]; candidates={r['symbol']:r for r in original['candidates']}
    for listing in listings:
        s=listing['symbol']; key=listing['listing']; eid=mappings.get(key); r=rich.get(eid)
        resolution='RESOLVED' if eid else ('UNRESOLVED' if key in queried else 'NOT_QUERIED')
        ps=price_status(s,r); flags=[]
        if resolution!='RESOLVED': flags.append(resolution)
        if ps!='SYMBOL_CURRENCY_COMPATIBLE': flags.append(ps)
        available=[] if r is None else [k for k in ('eps','eps_estimate','eps_surprise_pct','price_target','sentiment') if r[k] is not None]
        ready=resolution=='RESOLVED' and ps=='SYMBOL_CURRENCY_COMPATIBLE' and len(available)==5
        if r is not None:
            if r['eps_currency'] is None: flags.append('EPS_CURRENCY_UNKNOWN')
            if r['price_target'] is not None and r['target_currency']!=r['price_currency']: flags.append('TARGET_CURRENCY_MISMATCH')
            if r['sentiment']==0: flags.append('ZERO_SENTIMENT_NEWS_COUNT_UNKNOWN')
            flags.append('QUOTE_TIMESTAMP_NOT_PROVIDED')
        scout=candidates[s]
        records.append({**listing,'candidate_id':scout.get('candidate_evidence',{}).get('candidate_id'),
            'rp_entity_id':eid,'resolution':resolution,'price_status':ps,'research_data_complete':ready,
            'research_eligible':None,'eligibility_status':'NOT_EVALUATED_NO_RESEARCH_POLICY',
            'execution_authorized':False,'quality_flags':flags,'research':r,'scout':scout})
    if len(records)!=839 or len({r['listing'] for r in records})!=839: raise ValueError('Lost input rows')
    rc=Counter(r['resolution'] for r in records); pc=Counter(r['price_status'] for r in records)
    summary={'schema_version':'mcp-persistence-audit.v2','updated_at':now(),'scope':'RESEARCH_ONLY',
        'status':'IN_PROGRESS','source_trading_date':original['trading_date'],'input_count':839,
        'persisted_unique_entities':len(rich),'persisted_batch_count':len(receipts),'repeated_entities':sorted(set(duplicates)),
        'resolution_counts':dict(rc),'price_status_counts':dict(pc),'enriched_candidate_rows':sum(r['research'] is not None for r in records),
        'data_complete_rows':sum(r['research_data_complete'] for r in records),'research_eligible_count':None,
        'eligibility_status':'NOT_EVALUATED_NO_RESEARCH_POLICY','execution_authorized':False,
        'listing_corrections':load(RUN/'input/provenance.json')['listing_corrections'],
        'source_input_sha256':digest(RUN/'input/candidates.json'),'entity_batch_receipts':entity_receipts,
        'pending_listings':[r['listing'] for r in records if r['resolution']=='NOT_QUERIED'],
        'unresolved_listings':[r['listing'] for r in records if r['resolution']=='UNRESOLVED'],
        'pending_rich_ids':sorted({r['rp_entity_id'] for r in records if r['rp_entity_id'] and r['research'] is None})}
    if not summary['pending_listings'] and not summary['pending_rich_ids']:
        summary['status']='COLLECTION_COMPLETE_WITH_GAPS' if summary['unresolved_listings'] else 'COLLECTION_COMPLETE'
    summary['source_original_unchanged']=digest(POC/'output/candidates/US_INTRADAY_2026-09-16.json')==summary['source_input_sha256']
    if not summary['source_original_unchanged']: raise ValueError('Original source changed')
    atomic(RUN/'research_records.json',{'summary':summary,'records':records})
    atomic(RUN/'summary.json',summary)
    flat=[]
    for x in records:
        r=x['research'] or {}; sc=x['scout']
        flat.append({'symbol':x['symbol'],'listing':x['listing'],'name':x['name'],'rp_entity_id':x['rp_entity_id'],
            'resolution':x['resolution'],'price_status':x['price_status'],'context_score':sc.get('context_score'),
            'playbook_score':sc.get('playbook_score'),'capture_price':sc.get('capture_price'),
            'returned_ticker':r.get('ticker'),'returned_price':r.get('price'),'returned_currency':r.get('price_currency'),
            'change_1d_pct':r.get('change_1d_pct'),'eps_surprise_pct':r.get('eps_surprise_pct'),
            'sentiment':r.get('sentiment'),'price_target':r.get('price_target'),'reported_date':r.get('reported_date'),
            'research_data_complete':x['research_data_complete'],'research_eligible':None,
            'execution_authorized':False,'quality_flags':'|'.join(x['quality_flags'])})
    path=RUN/'research_records.csv'; temp=path.with_suffix('.csv.tmp')
    with temp.open('w',encoding='utf-8-sig',newline='') as f:
        w=csv.DictWriter(f,fieldnames=list(flat[0])); w.writeheader(); w.writerows(flat); f.flush(); os.fsync(f.fileno())
    os.replace(temp,path)
    summary['artifact_hashes']={n:digest(RUN/n) for n in ('research_records.json','research_records.csv')}
    atomic(RUN/'checkpoint_v2.json',summary)
    return summary

def selftest():
    obj={'columns':COLS,'rows':[['D8442A','AAPL',100,'USD',0,-.15,-.16,'USD','Q2',2026,'2026-07-30',6.25,110,120,100,110,'USD',0,'NEUTRAL',1000,'USD']]}
    rows=validate_rows(obj,1)
    checks={'valid_row':len(rows)==1,'zero_not_missing':rows[0]['sentiment']==0,
        'same_symbol':price_status('AAPL',rows[0])=='SYMBOL_CURRENCY_COMPATIBLE',
        'preferred_rejected':price_status('MPLX',{**rows[0],'ticker':'MPLXP'})=='RETURNED_TICKER_MISMATCH',
        'foreign_listing_rejected':price_status('PBA',{**rows[0],'ticker':'PPL.TO','price_currency':'CAD'})=='RETURNED_TICKER_MISMATCH',
        'currency_rejected':price_status('AAPL',{**rows[0],'price_currency':'CAD'})=='PRICE_CURRENCY_MISMATCH',
        'missing_row':price_status('AAPL',None)=='NO_RICH_DATA'}
    for name,bad,n in [('duplicate_id',{**obj,'rows':obj['rows']*2},2),('wrong_count',obj,2),
                        ('bad_width',{**obj,'rows':[obj['rows'][0][:-1]]},1)]:
        try: validate_rows(bad,n); checks[name]=False
        except ValueError: checks[name]=True
    if not all(checks.values()): raise AssertionError(checks)
    atomic(RUN/'validation_tests.json',{'passed':len(checks),'failed':0,'checks':checks,'tested_at':now()})
    return checks

if __name__=='__main__':
    ap=argparse.ArgumentParser(); ap.add_argument('--commit'); ap.add_argument('--expected',type=int); args=ap.parse_args()
    bootstrap(); selftest()
    if args.commit:
        if args.expected is None: raise SystemExit('--expected required')
        commit(args.commit,args.expected)
    s=audit()
    atomic(RUN/'requests_pending.json',{'listing_batches':[s['pending_listings'][i:i+50] for i in range(0,len(s['pending_listings']),50)],
        'rich_batches':[s['pending_rich_ids'][i:i+100] for i in range(0,len(s['pending_rich_ids']),100)]})
    print(json.dumps({k:v for k,v in s.items() if k not in ('pending_listings','unresolved_listings','pending_rich_ids','entity_batch_receipts')},ensure_ascii=True))
