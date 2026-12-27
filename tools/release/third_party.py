"""Writes THIRD-PARTY.md: every crate the programs are built from, with its licence texts. Stops
when a licence isn't one we can ship, or when there is no text for it.

    python tools/release/third_party.py dist/licences/THIRD-PARTY.md
"""

import json
import re
import subprocess
import sys
from html.parser import HTMLParser
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TARGETS = ("x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc")
PROGRAMS = {"purrametric", "purrametric-host", "purrametric-apo"}
OUR_LICENCE = "MIT OR Apache-2.0"
LICENCE_FILE = re.compile(r"^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)", re.IGNORECASE)

ACCEPTED = {
    "0BSD",
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSL-1.0",
    "CC0-1.0",
    "ISC",
    "MIT",
    "MIT-0",
    "Unicode-3.0",
    "Unlicense",
    "Zlib",
}


def shipped_crates(target):
    """What ends up in the programs, by package id. Tests and build scripts don't."""
    output = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target],
        cwd=ROOT,
        check=True,
        stdout=subprocess.PIPE,
    ).stdout
    metadata = json.loads(output)
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    ours = set(metadata["workspace_members"])
    todo = [id for id in ours if packages[id]["name"] in PROGRAMS]
    seen = set(todo)
    while todo:
        for dependency in nodes[todo.pop()]["deps"]:
            is_shipped = any(kind["kind"] is None for kind in dependency["dep_kinds"])
            if is_shipped and dependency["pkg"] not in seen:
                seen.add(dependency["pkg"])
                todo.append(dependency["pkg"])
    return {
        id: packages[id]
        for id in seen
        if id not in ours or packages[id]["license"] != OUR_LICENCE
    }


def chosen_licences(expression):
    """The licences to follow, or None if there is no way to accept the expression. Of several
    ways, the first one counts."""
    text = expression.replace("/", " OR ").replace("(", " ( ").replace(")", " ) ")
    tokens = re.sub(r" WITH (\S+)", r"_WITH_\1", text).split()

    def either():
        found = both()
        while tokens and tokens[0] == "OR":
            tokens.pop(0)
            other = both()
            found = found or other
        return found

    def both():
        found = single()
        while tokens and tokens[0] == "AND":
            tokens.pop(0)
            other = single()
            found = found and other and found + other
        return found

    def single():
        token = tokens.pop(0)
        if token == "(":
            found = either()
            tokens.pop(0)
            return found
        name = token.replace("_WITH_", " WITH ")
        return [name] if name in ACCEPTED else None

    return either()


def licence_texts(package):
    folder = Path(package["manifest_path"]).parent
    files = sorted(file for file in folder.iterdir() if LICENCE_FILE.match(file.name))
    files += [inner for file in files if file.is_dir() for inner in sorted(file.iterdir())]
    texts = [
        file.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
        for file in files
        if file.is_file() and file.suffix not in (".rs", ".html")
    ]
    return texts or [usual_text(package, name) for name in chosen_licences(package["license"])]


def usual_text(package, licence):
    """For crates that name their licence but leave out the text."""
    holders = ", ".join(re.sub(r"\s*<.*?>", "", author) for author in package["authors"])
    holders = holders or f"The {package['name']} contributors"
    if licence == "MIT":
        ours = (ROOT / "LICENSE-MIT").read_text(encoding="utf-8")
        return re.sub(r"Copyright .*", f"Copyright (c) {holders}", ours).strip()
    if licence == "Apache-2.0":
        return (ROOT / "LICENSE-APACHE").read_text(encoding="utf-8").strip()
    sys.exit(f"{package['name']} is under {licence}, but has no text of it.")


class PageText(HTMLParser):
    """The text of a web page, without its head."""

    def __init__(self, page):
        super().__init__()
        self.parts = []
        self.feed(page[page.index("<body") :])

    def handle_data(self, data):
        self.parts.append(data)

    def __str__(self):
        lines = (line.strip() for line in "".join(self.parts).splitlines())
        return re.sub(r"\n{3,}", "\n\n", "\n".join(lines)).strip()


def standard_library_text():
    """Rust's own library is in every program too, but cargo doesn't know about it."""
    toolchain = subprocess.run(
        ["rustc", "--print", "sysroot"], cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True
    ).stdout.strip()
    page = Path(toolchain, "share/doc/rust/COPYRIGHT-library.html")
    return str(PageText(page.read_text(encoding="utf-8")))


def main(out):
    crates = {}
    for target in TARGETS:
        crates |= shipped_crates(target)
    crates = sorted(crates.values(), key=lambda package: (package["name"], package["version"]))

    refused = [
        f"{package['name']} {package['version']}: {package['license']}"
        for package in crates
        if not chosen_licences(package["license"] or "none")
    ]
    if refused:
        sys.exit("These licences aren't accepted, see tools/release/third_party.py:\n" + "\n".join(refused))

    lines = ["# Software in Purrametric that others made", ""]
    names_by_text = {}
    for package in crates:
        name = f"{package['name']} {package['version']}"
        source = package.get("repository") or package.get("homepage") or ""
        lines.append(f"- {name}: {package['license']} {source}".rstrip())
        for text in licence_texts(package):
            names_by_text.setdefault(text, []).append(name)
    for notice in sorted(ROOT.glob("crates/*/src/*/NOTICE.md")):
        names_by_text[notice.read_text(encoding="utf-8").strip()] = [f"Support for {notice.parent.name.upper()}"]
    names_by_text[standard_library_text()] = ["Rust standard library"]
    for text, names in names_by_text.items():
        lines += ["", f"## {', '.join(names)}", "", "```text", text.replace("```", "'''"), "```"]

    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"{out}: {len(crates)} crates, {len(names_by_text)} licence texts")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
