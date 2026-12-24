"""MkDocs hook for this site.

Most pages under documentation/docs/ are symlinks to files elsewhere in the
repository (the README, docs/, CHANGELOG.md, ...), so the repository stays the
single source. This hook resolves each page's relative links from the real
location of its source file: a link to a file that is also part of the site
points at that page or asset, and a link to any other file or folder of the
repository points at it on GitHub. It also sets each page's "edit" button to
the real file.
"""

from __future__ import annotations

import os
import posixpath
import re

ROOT = os.path.realpath(os.path.join(os.path.dirname(__file__), ".."))
BRANCH = "main"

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
            here = posixpath.dirname(page.url) if not page.url.endswith("/") else page.url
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
