"""Compatibility entry point for the stricter typed SQLite correlation model."""
from pathlib import Path
import runpy
runpy.run_path(str(Path(__file__).with_name("coverage_join_model.py")), run_name="__main__")
