"""Prints the section of a version in CHANGELOG.md, each item on one line:

    python tools/release/notes.py 0.1.0 > notes.md
"""

import re
import sys
from pathlib import Path

CHANGELOG = Path(__file__).resolve().parents[2] / "CHANGELOG.md"


def section(version):
    text = CHANGELOG.read_text(encoding="utf-8")
    parts = re.split(r"^## (.+)$", text, flags=re.MULTILINE)
    sections = {heading.strip(): body.strip() for heading, body in zip(parts[1::2], parts[2::2])}
    if not sections.get(version):
        sys.exit(f"CHANGELOG.md says nothing about {version}")
    return sections[version]


def joined(text):
    """Without the line breaks an editor made, which GitHub would show."""
    return re.sub(r"(?<=\S)\n *(?=[^\s*-])", " ", text)


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    print(joined(section(sys.argv[1])))
