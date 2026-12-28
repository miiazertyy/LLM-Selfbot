"""Writes rust/src/entities.txt, what the names in a web page stand for ("&eacute;" is é), from the list Python has: a name
and what it is on a line, in order. Run it again only when that list changes, which it has not since 2011."""
from html.entities import html5
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "rust" / "src" / "entities.txt"

# A tab and a new line are a space here: in a page they come to the same.
rows = sorted((name, " " if what.isspace() and what < "!" else what) for name, what in html5.items())
OUT.write_text("".join(f"{name}\t{what}\n" for name, what in rows), encoding="utf-8", newline="\n")
print(f"{len(rows)} names, {OUT.stat().st_size} bytes")
