from pathlib import Path
import re,time,requests
ROOT=Path(__file__).resolve().parents[2]
ENV=ROOT/'env'/'trade.env'
SYMS=['AAPL','MSFT','NVDA','AMZN','META']
def creds():
 t=ENV.read_text(encoding='utf-8',errors='ignore')
 def get(names):
  for n in names:
   m=re.search(rf'^{n}=(.+)$',t,re.M)
   if m:return m.group(1).strip().strip('"')
  raise RuntimeError('missing '+str(names))
 return get(['ALPACA_API_KEY','ALPACA_API_KEY_ID']),get(['ALPACA_SECRET_KEY','ALPACA_API_SECRET','ALPACA_API_SECRET_KEY'])
def main():
 k,s=creds(); h={'APCA-API-KEY-ID':k,'APCA-API-SECRET-KEY':s}
 url='https://data.alpaca.markets/v2/stocks/snapshots'
 t=time.perf_counter(); r=requests.get(url,headers=h,params={'symbols':','.join(SYMS),'feed':'iex'},timeout=30); sec=time.perf_counter()-t
 print('stock_bulk5_http',r.status_code,'seconds',round(sec,3))
 try:j=r.json()
 except Exception:j={}
 found=sum(x in j for x in SYMS)
 print('symbols_found',found,'/',len(SYMS))
 print('RESULT','PASS' if r.status_code==200 and found==len(SYMS) else 'FAIL')
 if r.status_code!=200: print('error',str(j)[:500])
if __name__=='__main__':main()
