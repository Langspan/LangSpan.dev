"""Render the documentation with the repository's gate-checks generator."""
import os
from pathlib import Path
import sys

script = Path(__file__).resolve().with_name("gate-checks.sh")
os.execvp("bash", ["bash", str(script), "gen-docs", *sys.argv[1:]])
