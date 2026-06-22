"""out_discord — Discord 출력 채널(bot 커맨드·formatters·LLM advisor·brief_writer).

engine 결과를 Discord로 출력하는 표면 레이어. 최상위 패키지명이 `discord`(discord.py)가
아니라 `out_discord`인 이유: 설치된 discord.py 패키지를 shadow하지 않기 위함(`import discord`는
site-packages로 해석되어야 한다).
"""
