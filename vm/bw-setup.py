#!/usr/bin/python3
"""Makes the bandwidth benchmark's files in /tmp/bw (see bwvnc.py): a text
document and five local web pages with text and pictures."""
import os, random
D = "/tmp/bw"
os.makedirs(f"{D}/web", exist_ok=True)
random.seed(10)
WORDS = ("network session desktop remote server client picture sound window screen office report "
         "budget planning engineer quarter growth region customer support update release version "
         "keyboard mouse browser document meeting schedule project team design review").split()
def sentence():
    w = random.choices(WORDS, k=random.randint(8, 18))
    return " ".join(w).capitalize() + "."
def paragraph():
    return " ".join(sentence() for _ in range(random.randint(3, 6)))
with open(f"{D}/text.txt", "w") as f:
    f.write("\n\n".join(paragraph() for _ in range(40)) + "\n")
def picture(i):
    # A chart-like picture: bars and a gradient, different on each page.
    bars = "".join(f'<rect x="{20 + j * 45}" y="{220 - h}" width="35" height="{h}" fill="hsl({(i * 70 + j * 30) % 360},60%,50%)"/>'
                   for j, h in enumerate(random.sample(range(30, 200), 10)))
    return (f'<svg width="500" height="240" xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="g{i}">'
            f'<stop offset="0" stop-color="hsl({i * 50},70%,85%)"/><stop offset="1" stop-color="hsl({i * 50 + 120},70%,70%)"/>'
            f'</linearGradient></defs><rect width="500" height="240" fill="url(#g{i})"/>{bars}</svg>')
for n in range(1, 6):
    body = []
    for s in range(12):
        body.append(f"<h2>{sentence()[:-1]}</h2>")
        body.append(f"<p>{paragraph()}</p><p>{paragraph()}</p>")
        if s % 2 == 0:
            body.append(f"<figure>{picture(n * 12 + s)}<figcaption>{sentence()}</figcaption></figure>")
    nxt = n % 5 + 1
    with open(f"{D}/web/page{n}.html", "w") as f:
        f.write(f"""<!DOCTYPE html><html><head><meta charset="utf-8"><title>Page {n}</title>
<style>body{{font-family:sans-serif;max-width:52em;margin:2em auto;line-height:1.5;color:#222}}
h2{{color:#2a5d9f}} figure{{margin:1.5em 0}} nav{{background:#eef;padding:.5em}}</style></head>
<body><nav>Example site · <a href="page{nxt}.html">Next page</a></nav><h1>Page {n}: {sentence()[:-1]}</h1>
{''.join(body)}<p><a href="page{nxt}.html">Next page</a></p></body></html>""")
os.chmod(D, 0o755)
print("ok")
