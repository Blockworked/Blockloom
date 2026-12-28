"""Point the desktop and browser editors at one local Blockstitch checkout."""
import json
from pathlib import Path
import os
import sys

crates = Path(os.environ["checkout"]).resolve() / "crates"
paths = [crates / f"blockstitch-{name}" for name in ("core", "view", "gpui")]
for path in paths:
    if not (path / "Cargo.toml").is_file():
        sys.exit(f"Missing {path}: pass the Blockstitch checkout to just blockstitch-local")
config = Path(".cargo/config.toml")
config.write_text("paths = " + json.dumps([p.as_posix() for p in paths], ensure_ascii=False) + "\n", encoding="utf-8")
