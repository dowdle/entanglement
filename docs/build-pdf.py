#!/usr/bin/python3
"""Builds the User's Guide PDF from docs/USERS-GUIDE.md.

The Markdown becomes one HTML page (python3-markdown) with a cover and print
styles, which Google Chrome or Chromium prints to PDF. Run from anywhere:

    docs/build-pdf.py [OUTPUT.pdf]
    docs/build-pdf.py --roadmap       copies ROADMAP.md into the guide

The default output is docs/Entanglement-Users-Guide-VERSION.pdf, with the
version the guide names; it takes the place of the one for the version
before, and README.md's link follows. The guide's last chapter is a copy of ROADMAP.md, which the second form makes; the first
refuses to build while that copy is out of date, or while the release notes
(the chapter before it) lack the version the guide names. Needs
python3-markdown and google-chrome or chromium.

SPDX-License-Identifier: GPL-3.0-or-later
"""

import argparse
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

import markdown

DOCS = pathlib.Path(__file__).resolve().parent
SOURCE = DOCS / "USERS-GUIDE.md"
ROADMAP = DOCS.parent / "ROADMAP.md"
README = DOCS.parent / "README.md"
NAME = "Entanglement-Users-Guide"
ROADMAP_HEADING = "## 12. Roadmap"
ROADMAP_INTRO = """What has been done and what may come: a copy of `ROADMAP.md` in
Entanglement's repository, as it was for this version. It is a working
document for developers, with technical notes; the release notes in
[chapter 11](#11-release-notes) say more briefly what each version brought.
Plans change as the work goes on."""

CSS = """
@page { size: Letter; margin: 0.8in 0.85in 0.85in 0.85in;
        @bottom-center { content: counter(page); font: 9pt Cantarell, 'Noto Sans', sans-serif; color: #6b7280; }
        @top-right { content: "Entanglement User's Guide"; font: 8.5pt Cantarell, 'Noto Sans', sans-serif; color: #9aa1ab; } }
@page :first { margin: 0; @bottom-center { content: none; } @top-right { content: none; } }
html { font: 10.5pt/1.5 'Noto Sans', Cantarell, 'DejaVu Sans', sans-serif; color: #1f2328; }
body { margin: 0; }
.cover { height: 11in; box-sizing: border-box; padding: 2.6in 1in 1in; text-align: center; break-after: page;
         background: linear-gradient(180deg, #ffffff 0%, #ffffff 62%, #f2f4f7 100%); }
.cover img { width: 5.4in; }
.cover h1 { font: 700 30pt Cantarell, sans-serif; margin: .55in 0 .1in; border: 0; color: #14171c; }
.cover .sub { font-size: 13pt; color: #4b5563; margin: 0; }
.cover .meta { position: absolute; left: 0; right: 0; top: 9.4in; font-size: 10pt; color: #6b7280; }
.cover .bar { width: 1.3in; height: 5px; margin: .35in auto 0; border-radius: 3px;
              background: linear-gradient(90deg, #e0261b 0 50%, #1f63e0 50% 100%); }
.toc { break-after: page; }
.toc h2 { margin-top: 0; }
.toc ol { padding-left: 1.4em; font-size: 11.5pt; line-height: 2; }
.toc a { color: #1f2328; text-decoration: none; }
h1, h2, h3 { font-family: Cantarell, 'Noto Sans', sans-serif; color: #14171c; line-height: 1.25; break-after: avoid; }
h2 { font-size: 19pt; margin: 0 0 .5em; padding-bottom: .25em; border-bottom: 3px solid;
     border-image: linear-gradient(90deg, #e0261b 0 8%, #1f63e0 8% 16%, #d0d4da 16% 100%) 1; }
h2.chapter { break-before: page; }
h3 { font-size: 13pt; margin: 1.5em 0 .4em; }
h4 { font: 700 11pt Cantarell, 'Noto Sans', sans-serif; margin: 1.3em 0 .4em; break-after: avoid; }
p, li { orphans: 3; widows: 3; }
p:has(+ pre), p:has(+ table), p:has(+ p > img:only-child) { break-after: avoid; }
a { color: #1f63e0; text-decoration: none; }
code { font: 9pt 'Noto Sans Mono', 'DejaVu Sans Mono', monospace; background: #f2f4f7; padding: .1em .3em; border-radius: 3px; }
pre { background: #f5f6f8; border: 1px solid #e2e5e9; border-left: 4px solid #1f63e0; border-radius: 4px;
      padding: .6em .9em; overflow: hidden; white-space: pre-wrap; break-inside: avoid; }
pre code { background: none; padding: 0; font-size: 8.6pt; line-height: 1.45; }
table { border-collapse: collapse; width: 100%; margin: .8em 0 1em; font-size: 9.4pt; break-inside: auto; }
tr { break-inside: avoid; }
th { background: #14171c; color: #fff; text-align: left; font-weight: 600; }
th, td { padding: .4em .6em; vertical-align: top; border: 1px solid #d9dde3; }
tr:nth-child(even) td { background: #f7f8fa; }
blockquote { margin: 1em 0; padding: .5em 1em; background: #eef3fd; border-left: 4px solid #1f63e0; border-radius: 4px; }
blockquote p { margin: .2em 0; }
img { max-width: 100%; box-sizing: border-box; }
p.figure, p:has(> img:only-child) { text-align: center; margin: 1em 0; break-inside: avoid; }
p.figure img, p:has(> img:only-child) img { border: 1px solid #d0d4da; border-radius: 6px; box-shadow: 0 2px 8px rgb(0 0 0 / 12%); }
p.diagram img { border: 0; box-shadow: none; }
hr { display: none; }
"""


def roadmap_chapter():
    """ROADMAP.md as the guide's last chapter: its title dropped, its stages
    sections of the chapter, and its indents doubled, since Python's Markdown
    takes a nested list only from four spaces (GitHub, from two)."""
    lines = ROADMAP.read_text().rstrip("\n").split("\n")
    assert lines[0].startswith("# "), "ROADMAP.md starts with its title"
    out, section = [], 0
    for line in lines[1:]:
        if line.startswith("## "):
            section += 1
            line = f"### 12.{section} " + re.sub(r"^(\d+[a-z]?)\. ", r"Stage \1: ", line[3:])
        elif line.startswith("### "):
            line = "#### " + re.sub(r"^(\d+\.\d+) ", r"Stage \1: ", line[4:])
        else:
            # A list right after a paragraph needs a blank line before it.
            if line.startswith("- ") and out[-1] and not out[-1].startswith(("- ", " ", "#")):
                out.append("")
            line = " " * (len(line) - len(line.lstrip(" "))) + line
            # Links are from the repository's folder; the guide is in docs.
            line = re.sub(r"\]\((?!https?:|#)", "](../", line)
        out.append(line)
    return f"{ROADMAP_HEADING}\n\n{ROADMAP_INTRO}\n" + "\n".join(out) + "\n"


def update_roadmap():
    text = SOURCE.read_text()
    at = text.find(f"\n{ROADMAP_HEADING}\n")
    if at < 0:
        sys.exit(f"USERS-GUIDE.md has no '{ROADMAP_HEADING}' chapter, which must come last")
    SOURCE.write_text(text[:at + 1] + roadmap_chapter())
    print(SOURCE)


def main():
    p = argparse.ArgumentParser(description="Builds the User's Guide PDF.")
    p.add_argument("output", nargs="?", metavar="OUTPUT.pdf", help="(default: docs/Entanglement-Users-Guide-VERSION.pdf)")
    p.add_argument("--roadmap", action="store_true", help="copy ROADMAP.md into the guide's last chapter, and stop")
    args = p.parse_args()
    if args.roadmap:
        return update_roadmap()
    text = SOURCE.read_text()
    if not text.endswith("\n" + roadmap_chapter()):
        sys.exit("The guide's roadmap chapter differs from ROADMAP.md: run docs/build-pdf.py --roadmap")
    # The cover replaces the Markdown's title block (logo, title, version,
    # licence, contents), which is for reading on GitHub.
    head, body = text.split("\n---\n", 1)
    version = re.search(r"^Version .*$", head, re.M).group(0)
    number = re.match(r"Version (\d+(?:\.\d+)+)", version).group(1)
    if f"\n### {number} (" not in text:
        sys.exit(f"The guide's release notes have no section for {number}")
    output = pathlib.Path(args.output).resolve() if args.output else DOCS / f"{NAME}-{number}.pdf"
    contents = re.search(r"\*\*Contents\*\*\n\n(.*?)\n\n", head + "\n\n", re.S).group(1)

    html_body = markdown.markdown(body, extensions=["tables", "fenced_code", "toc", "attr_list", "md_in_html"])
    # Each numbered chapter starts a page.
    html_body = re.sub(r'<h2 id="(\d+-)', r'<h2 class="chapter" id="\1', html_body)
    html_body = html_body.replace('<p><img alt="How the pieces', '<p class="figure diagram"><img alt="How the pieces')
    toc = markdown.markdown(contents)

    page = f"""<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><base href="{DOCS.as_uri()}/">
<title>Entanglement User's Guide</title><style>{CSS}</style></head><body>
<section class="cover">
  <img src="../data/logo/entanglement-wordmark-flat.png" alt="Entanglement">
  <div class="bar"></div>
  <h1>User's Guide</h1>
  <p class="sub">Your own Linux desktop on a server, from anywhere</p>
  <p class="meta">{version}<br>https://github.com/dowdle/entanglement<br>
  Free software under the GNU General Public License, version 3 or later</p>
</section>
<section class="toc"><h2>Contents</h2>{toc}</section>
{html_body}
</body></html>"""

    chrome = shutil.which("google-chrome") or shutil.which("chromium-browser") or shutil.which("chromium")
    if not chrome:
        sys.exit("needs google-chrome or chromium")
    with tempfile.TemporaryDirectory() as tmp:
        html = pathlib.Path(tmp) / "guide.html"
        html.write_text(page)
        subprocess.run([chrome, "--headless", "--disable-gpu", "--no-sandbox", f"--user-data-dir={tmp}/profile",
                        "--no-pdf-header-footer", "--allow-file-access-from-files", "--run-all-compositor-stages-before-draw",
                        "--virtual-time-budget=5000", f"--print-to-pdf={output}", html.as_uri()],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if not args.output:
        for old in DOCS.glob(f"{NAME}*.pdf"):
            if old != output:
                old.unlink()
        README.write_text(re.sub(rf"docs/{NAME}[-.\d]*\.pdf", f"docs/{output.name}", README.read_text()))
    print(output)


if __name__ == "__main__":
    main()
