"""stockbot.surface.discord — Discord 운영표면(bot 커맨드·formatters·LLM advisor·brief_writer).

트레이드 코어의 산출(candidate 파일·durable 스토어·export 스냅샷)을 Discord로 출력하는 keyless
표면 레이어. 서브패키지명이 `discord`(discord.py)가 아니라 `stockbot.surface.discord`인 이유: 설치된
discord.py 패키지를 shadow 하지 않기 위함(`import discord`는 site-packages 로 해석되어야 한다).
"""
