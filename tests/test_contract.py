"""The panel still answers what tests/contract/answers says: the Rust app is held to the same (docs/RUST_PORT.md). When an
answer changes on purpose: python tests/contract/contract.py record, and the Rust side with it."""
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.exit(subprocess.run([sys.executable, str(HERE / "contract" / "contract.py"), "check"]).returncode)
