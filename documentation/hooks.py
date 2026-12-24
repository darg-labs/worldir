"""MkDocs hook for this site.

The site is built from files that already live in the repository (the README,
docs/, CHANGELOG.md, ...), so they have a single source. PAGES maps a path in
the site to the repository file or folder it comes from; this hook adds those
files to the build, then resolves each page's relative links from the real
location of its source file: a link to a file that is also part of the site
points at that page or asset, and a link to any other file or folder of the
repository points at it on GitHub. Each page's "edit" button opens the real
file.
"""

from __future__ import annotations

import os
import posixpath
import re

from mkdocs.structure.files import File

ROOT = os.path.realpath(os.path.join(os.path.dirname(__file__), ".."))
BRANCH = "main"

# path in the site -> file or folder in the repository
PAGES = {
    "adr": "docs/adr",
    "agent-skill.md": "skills/worldir/SKILL.md",
    "agents.md": "docs/agents.md",
    "assets": "docs/assets",
    "benchmarks.md": "docs/benchmarks.md",
    "changelog.md": "CHANGELOG.md",
    "claims.md": "CLAIMS.md",
    "contributing.md": "CONTRIBUTING.md",
    "index.md": "README.md",
    "ir.md": "docs/ir.md",
    "json-output.md": "docs/json-output.md",
    "mcp.md": "docs/mcp.md",
    "roadmap.md": "ROADMAP.md",
}

# real path of every site file -> its File object
_site: dict = {}

_MD_LINK = re.compile(r"(\]\()([^)\s]+)((?:\s+\"[^\"]*\")?\))")
_HTML_ATTR = re.compile(r"""(\s(?:src|href)=")([^"]+)(")""")
_FENCE = re.compile(r"^(\s*)(```|~~~)")


def _repo_rel(path: str) -> str | None:
    rel = os.path.relpath(path, ROOT)
    if rel.startswith(".."):
        return None
    return rel.replace(os.sep, "/")


def on_files(files, config, **kwargs):
    for dest, src in PAGES.items():
        real = os.path.join(ROOT, src)
        if os.path.isdir(real):
            for dirpath, _, names in os.walk(real):
                for name in sorted(names):
                    path = os.path.join(dirpath, name)
                    sub = os.path.relpath(path, real).replace(os.sep, "/")
                    files.append(File.generated(config, f"{dest}/{sub}", abs_src_path=path))
        else:
            files.append(File.generated(config, dest, abs_src_path=real))
    _site.clear()
    for f in files:
        if not f.abs_src_path:
            continue
        real = os.path.realpath(f.abs_src_path)
        _site[real] = f
        rel = _repo_rel(real)
        if rel is not None:
            f.edit_uri = rel
    return files


def _rewrite(target: str, page, config, html: bool) -> str:
    if re.match(r"^[a-zA-Z][a-zA-Z0-9+.-]*:|^#|^/", target):
        return target
    path, sep, anchor = target.partition("#")
    if not path:
        return target
    base = os.path.dirname(os.path.realpath(page.file.abs_src_path))
    real = os.path.realpath(os.path.join(base, path))
    frag = sep + anchor
    hit = _site.get(real)
    if hit is None and os.path.isdir(real):
        # a folder whose README is a page of the site: link the page
        hit = _site.get(os.path.join(real, "README.md"))
    if hit is not None:
        if html:
            here = page.url if page.url.endswith("/") else posixpath.dirname(page.url)
            return posixpath.relpath(hit.url or ".", here or ".") + frag
        return posixpath.relpath(hit.src_uri, posixpath.dirname(page.file.src_uri) or ".") + frag
    rel = _repo_rel(real)
    if rel is not None and os.path.exists(real):
        kind = "tree" if os.path.isdir(real) else "blob"
        repo = config["repo_url"].rstrip("/")
        return f"{repo}/{kind}/{BRANCH}/{rel}{frag}"
    return target


def on_page_markdown(markdown, page, config, files, **kwargs):
    out = []
    in_fence = None
    for line in markdown.split("\n"):
        m = _FENCE.match(line)
        if m:
            if in_fence is None:
                in_fence = m.group(2)
            elif m.group(2) == in_fence:
                in_fence = None
            out.append(line)
            continue
        if in_fence is None:
            line = _MD_LINK.sub(
                lambda m: m.group(1) + _rewrite(m.group(2), page, config, False) + m.group(3), line
            )
            line = _HTML_ATTR.sub(
                lambda m: m.group(1) + _rewrite(m.group(2), page, config, True) + m.group(3), line
            )
        out.append(line)
    return "\n".join(out)
