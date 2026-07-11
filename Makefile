PYTHON := .venv/bin/python
PIP    := .venv/bin/pip
PYTEST := .venv/bin/pytest
RUFF   := .venv/bin/ruff
MYPY   := .venv/bin/mypy

.PHONY: help install test lint fmt typecheck check clean

help:
	@echo "make install   — install all deps into .venv"
	@echo "make test      — run full test suite"
	@echo "make test-cov  — run tests with coverage report"
	@echo "make lint      — ruff lint check"
	@echo "make fmt       — ruff format (auto-fix)"
	@echo "make typecheck — mypy type check"
	@echo "make check     — lint + typecheck + test (pre-commit)"
	@echo "make clean     — remove .pytest_cache, .mypy_cache, .ruff_cache"

install:
	$(PIP) install -e ".[dev]"

test:
	$(PYTEST)

test-cov:
	$(PYTEST) --cov --cov-report=term-missing

lint:
	$(RUFF) check engine/ trade/ v3_discord/ v3_trader/ dashboard/ tests/ scripts/

fmt:
	$(RUFF) format engine/ trade/ v3_discord/ v3_trader/ dashboard/ tests/ scripts/
	$(RUFF) check --fix engine/ trade/ v3_discord/ v3_trader/ dashboard/ tests/ scripts/

typecheck:
	$(MYPY) engine/ v3_discord/ v3_trader/ dashboard/

check: lint typecheck test

clean:
	rm -rf .pytest_cache .mypy_cache .ruff_cache htmlcov .coverage
