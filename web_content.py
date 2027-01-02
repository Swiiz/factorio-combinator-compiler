"""Turns docs/ide/*.md and examples/ into what the online IDE loads.

Used by build.py. Every problem raises ContentError with the file to fix.
"""
import html
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent
DOCS = ROOT / "docs" / "ide"
EXAMPLES = ROOT / "examples"
SOURCE_SUFFIXES = {".c", ".asm", ".h"}
CONTROLS = {"select", "toggle", "number", "stepper"}
# keys that scripts assemble at run time, so a source scan cannot see them
DYNAMIC_KEYS = [f"tab.{n}" for n in
                ("preview", "blueprint", "assembly", "statistics", "passes", "analysis", "problems")]
DYNAMIC_KEYS += [f"kind.{n}" for n in ("decider", "arithmetic", "constant", "lamp", "other")]


class ContentError(Exception):
    pass


def read(path):
    return path.read_text(encoding="utf-8-sig").replace("\r\n", "\n")


def files(folder):
    found = sorted((DOCS / folder).glob("*.md"))
    if not found:
        raise ContentError(f"docs/ide/{folder} has no .md files")
    return found


def sections(text):
    """`## key` + body pairs, ignoring anything before the first heading."""
    parts = re.split(r"^## (.+)$", text, flags=re.M)
    return [(parts[i].strip(), parts[i + 1].strip()) for i in range(1, len(parts), 2)]


def titled(path, text):
    """`# title`, a one-paragraph summary, then the rest."""
    match = re.match(r"\s*# ([^\n]+)\n\s*(.+?)(?:\n\s*\n(.*))?\s*$", text, flags=re.S)
    if not match:
        raise ContentError(f"{path}: expected '# title' followed by a summary paragraph")
    return match[1].strip(), match[2].strip(), (match[3] or "").strip()


def strings():
    out = {}
    for path in files("strings"):
        for key, value in sections(read(path)):
            if key in out:
                raise ContentError(f"{path}: duplicate text key '{key}'")
            out[key] = value
    return out


def settings():
    out = []
    for path in files("settings"):
        match = re.match(r"---\n(.*?)\n---\n(.*)", read(path), flags=re.S)
        if not match:
            raise ContentError(f"{path}: missing '---' front matter")
        meta = dict(tuple(p.strip() for p in line.split(":", 1))
                    for line in match[1].splitlines() if ":" in line)
        for field in ("id", "group", "control", "default"):
            if field not in meta:
                raise ContentError(f"{path}: front matter needs '{field}'")
        if meta["control"] not in CONTROLS:
            raise ContentError(f"{path}: control must be one of {sorted(CONTROLS)}")
        if meta["group"] not in ("compiler", "appearance"):
            raise ContentError(f"{path}: group must be compiler or appearance")
        if meta["control"] == "select":
            if "options" not in meta:
                raise ContentError(f"{path}: a select needs 'options: value=Label; ...'")
            meta["options"] = [[p.strip() for p in o.split("=", 1)] for o in meta["options"].split(";")]
        meta["label"], meta["summary"], meta["details"] = titled(path, match[2])
        out.append(meta)
    ids = [s["id"] for s in out]
    if len(ids) != len(set(ids)):
        raise ContentError("docs/ide/settings: two files use the same id")
    return out


def lessons():
    out = []
    for path in files("lessons"):
        title, summary, rest = titled(path, read(path))
        match = re.search(r"```c\n(.*?)\n```", rest, flags=re.S)
        if not match:
            raise ContentError(f"{path}: a lesson needs one ```c block")
        out.append({"id": re.sub(r"^[0-9a-z]+-", "", path.stem), "title": title, "summary": summary,
                    "code": match[1] + "\n", "notes": rest[match.end():].strip()})
    return out


def pages():
    out = []
    for path in files("pages"):
        title, summary, body = titled(path, read(path))
        out.append({"id": path.stem, "title": title, "summary": summary, "body": body})
    return out


def examples():
    described = dict(sections(read(DOCS / "examples.md")))
    out = {}
    for path in sorted(EXAMPLES.rglob("*")):
        if not path.is_file() or path.suffix not in SOURCE_SUFFIXES:
            continue
        name = path.relative_to(EXAMPLES).as_posix()
        source = read(path)
        # colour screens have no program counter, so there is no second backend
        # to compare against; skip them in the online IDE like the tests do
        if "#colorscreen" in source:
            continue
        first = re.match(r"\s*(?://|;)\s*(.*)", source)
        out[name] = {"source": source, "description": described.get(name) or (first[1] if first else "")}
    if not out:
        raise ContentError("examples/ has no .c or .asm files")
    stale = sorted(set(described) - set(out))
    if stale:
        raise ContentError(f"docs/ide/examples.md describes missing files: {', '.join(stale)}")
    return out


def load():
    hints = sections(read(DOCS / "hints.md"))
    for pattern, _ in hints:
        try:
            re.compile(pattern)
        except re.error as error:
            raise ContentError(f"docs/ide/hints.md: bad pattern '{pattern}': {error}")
    return {"strings": strings(), "settings": settings(), "lessons": lessons(), "pages": pages(),
            "hints": hints, "cheatsheet": read(DOCS / "cheatsheet.md").strip(),
            "factorio": read(DOCS / "factorio.md").strip(), "examples": examples()}


def check_keys(content, web):
    used = set(DYNAMIC_KEYS)
    used.update(re.findall(r"\{\{([\w.]+)\}\}", read(web / "index.html")))
    for script in web.glob("*.js"):
        used.update(re.findall(r"\bt\('([\w.]+)'\s*[,)]", read(script)))
    missing = sorted(used - set(content["strings"]))
    if missing:
        raise ContentError(f"docs/ide/strings is missing: {', '.join(missing)}")


def generate(web, dist):
    """Write dist/content.json and fill the text placeholders of dist/index.html."""
    content = load()
    check_keys(content, web)
    page = re.sub(r"\{\{([\w.]+)\}\}", lambda m: html.escape(content["strings"][m[1]]), read(web / "index.html"))
    (dist / "index.html").write_text(page, encoding="utf-8")
    (dist / "content.json").write_text(json.dumps(content, ensure_ascii=False), encoding="utf-8")
