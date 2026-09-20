from pathlib import Path
import re,time,json,requests,concurrent.futures as cf
ROOT=Path(__file__).resolve().parents[2]; ENV=ROOT/'env'/'trade.env'; SYMS=['AAPL','MSFT','NVDA','AMZN','META']
def env(name):
 t=ENV.read_text(encoding='utf-8',errors='ignore'); m=re.search(rf'^{name}=(.+)$',t,re.M); return m.group(1).strip().strip('"') if m else None
H=lambda:{'APCA-API-KEY-ID':env('ALPACA_API_KEY'),'APCA-API-SECRET-KEY':env('ALPACA_SECRET_KEY')}
def chain(sym):
 t=time.perf_counter(); r=requests.get(f'https://data.alpaca.markets/v1beta1/options/snapshots/{sym}',headers=H(),params={'feed':'indicative','limit':1000},timeout=60); sec=time.perf_counter()-t
 try:j=r.json()
 except:j={}
 snaps=j.get('snapshots',{}) if isinstance(j,dict) else {}; vals=list(snaps.values()); fields={'quote':0,'trade':0,'iv':0,'greeks':0}
 for v in vals:
  fields['quote']+=bool(v.get('latestQuote')); fields['trade']+=bool(v.get('latestTrade')); fields['iv']+=v.get('impliedVolatility') is not None; fields['greeks']+=bool(v.get('greeks'))
 return {'symbol':sym,'http':r.status_code,'sec':round(sec,3),'contracts':len(snaps),'fields':fields,'next':bool(j.get('next_page_token')) if isinstance(j,dict) else False,'error':str(j)[:250] if r.status_code!=200 else ''}
def main():
 t=time.perf_counter()
 with cf.ThreadPoolExecutor(max_workers=5) as ex: rows=list(ex.map(chain,SYMS))
 for x in rows: print(x)
 print('TOTAL_SECONDS',round(time.perf_counter()-t,3)); print('TOTAL_CONTRACTS',sum(x['contracts'] for x in rows)); print('RESULT','PASS' if all(x['http']==200 and x['contracts']>0 for x in rows) else 'FAIL')
 out=ROOT/'research'/'mcp_research_poc'/'output'/'local_mcp_test'/'alpaca_options5_probe.json'; out.parent.mkdir(parents=True,exist_ok=True); out.write_text(json.dumps(rows,indent=2),encoding='utf-8'); print('saved',out)
if __name__=='__main__':main()
