"""Archetype specialist detectors (pure, L4 funnel layer).

Each detector is a pure function over a daily-bar sequence — no I/O, no broker /
feed dependency — that surfaces a HIGH-RECALL setup for the scanner. The precise
breakout/entry confirmation is the trader activation layer's job, not here.
"""
