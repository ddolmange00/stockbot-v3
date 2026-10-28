"""Re-summarize replay_rows.csv (the simulation is not re-run) with the fixed stop2 aggregation."""
import os
import sys

here = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, here)
import pandas as pd  # noqa: E402
import replay as R  # noqa: E402

pd.set_option("display.width", 280)
pd.set_option("display.max_columns", 30)
df = pd.read_csv(os.path.join(here, "replay_rows.csv"))
cols = ["set", "arm", "stop", "m", "candidates", "fills", "fill_rate", "broke_out_unfilled",
        "median_entry_vs_pivot_atr", "entry_vs_pivot_mean", "stop2_rate", "n_done", "mfe5_med",
        "mae5_med", "net5_mean", "net5_med", "x_room_med"]
cal = R.summarize(df[df.win == "CAL"], "CAL")
print(cal[cols].to_string())
ok = cal[(cal.arm == "NEW") & (cal.stop == "NEW") & (cal.fill_rate >= 0.45)]
m_star = ok.sort_values("net5_med", ascending=False).m.iloc[0]
print("CHOSEN m (calibration rule):", m_star)
ev = df[df.win == "EVAL"]
for lab, sub in [("EVAL", ev), ("EVAL-KR", ev[ev.market == "KR"]), ("EVAL-US", ev[ev.market == "US"])]:
    print(R.summarize(sub, lab)[cols].to_string())
for col in ["support", "contraction", "higher_lows"]:
    for val in [True, False]:
        sub = ev[(ev[col] == val) & (((ev.arm == "NEW") & (ev.m == m_star) & (ev.stop == "NEW"))
                                     | ((ev.arm == "OLD") & (ev.stop == "OLD")))]
        print(col, val)
        print(R.summarize(sub, col)[["arm", "m", "candidates", "fills", "fill_rate", "stop2_rate",
                                      "n_done", "mfe5_med", "mae5_med", "net5_mean", "net5_med"]].to_string())
