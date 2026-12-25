"""Makes web/he.js (Hebrew for the browser page) and web/emoji.js.

    python tools/web_texts.py            write them
    python tools/web_texts.py --missing  only say which texts have no Hebrew

Hebrew comes from the app's own table (src/ui/i18n.rs); texts only the page has are in
tools/web_he.txt, one a line: English|Hebrew. A text is found where the scripts say T("…") or
N("…"). Emoji and their names come from the `emojis` crate, their Hebrew words from src/emoji.rs.
"""
import glob
import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
STRING = r'"((?:[^"\\]|\\.)*)"'


def read(*path):
    with open(os.path.join(ROOT, *path), encoding="utf-8") as f:
        return f.read()


def unescape(s):
    s = re.sub(r"\\u\{([0-9a-fA-F]+)\}", lambda m: chr(int(m[1], 16)), s)
    return json.loads('"' + s.replace("\\'", "'") + '"')


# T and N mark a text; the others hand theirs on to T.
CALLS = r"\b(T|N|optRow|toggle1|label1|lab|paneHead|idle|radio|numberIn|num|mode|field|st|part)\("


def texts():
    """Every text the page may show, in the order it first appears."""
    out = {}
    for path in sorted(glob.glob(os.path.join(ROOT, "web", "*.js"))):
        name = os.path.basename(path)
        if name in ("he.js", "emoji.js"):
            continue
        code = read("web", name)
        for m in re.finditer(CALLS, code):
            for s in strings(code, m.end()):
                # keys and other words for the program, not for people
                if s.strip() and (m[1] in "TN" or not re.fullmatch(r"[a-z_0-9-]+|[{\[/.].*", s)):
                    out.setdefault(s, name)
    return out


def strings(code, i):
    """The "…" inside a call that starts at i, without the ones something is compared with."""
    depth = 1
    while depth:
        c = code[i]
        if c == '"':
            m = re.compile(STRING).match(code, i)
            if not re.search(r"[!=]==\s*$", code[max(0, i - 6):i]):
                yield unescape(m[1])
            i = m.end()
            continue
        if c == "`":
            return  # built from parts, each with its own T
        depth += {"(": 1, ")": -1}.get(c, 0)
        i += 1


def hebrew():
    table = {unescape(a): unescape(b) for a, b in re.findall(STRING + r"\s*=>\s*" + STRING, read("src", "ui", "i18n.rs"))}
    for line in read("tools", "web_he.txt").splitlines():
        if "|" in line and not line.startswith("#"):
            a, b = line.split("|", 1)
            table[a.replace("\\n", "\n")] = b.replace("\\n", "\n")
    return table


def write(name, text):
    with open(os.path.join(ROOT, "web", name), "w", encoding="utf-8", newline="\n") as f:
        f.write(text)


def emoji():
    crate = sorted(glob.glob(os.path.expanduser("~/.cargo/registry/src/*/emojis-0.9*/src/gen/mod.rs")))[-1]
    with open(crate, encoding="utf-8") as f:
        rows = re.findall(r'Emoji \{ emoji: "([^"]+)", name: "([^"]+)".*?group: Group::(\w+), skin_tone: (None|Some\([^}]*?\)),', f.read())
    groups, seen = {}, set()
    for e, name, group, tone in rows:
        if tone != "None" and "Default" not in tone and "::Default" not in tone:
            continue
        if e not in seen:
            seen.add(e)
            groups.setdefault(group, []).append(e + " " + name)
    words = dict(re.findall(r'\("([^"]+)", "([^"]+)"\)', read("src", "emoji.rs").split("];")[0]))
    names = {"SmileysAndEmotion": "Smileys", "PeopleAndBody": "People", "AnimalsAndNature": "Animals & nature", "FoodAndDrink": "Food & drink", "TravelAndPlaces": "Travel & places", "Activities": "Activities", "Objects": "Objects", "Symbols": "Symbols", "Flags": "Flags"}
    out = ["// Made by tools/web_texts.py: the emoji by group, each with its name, and Hebrew words for the common ones.", '"use strict";', "const EMOJI = ["]
    out += [f"  [{json.dumps(names[g])}, {json.dumps('|'.join(v), ensure_ascii=False)}]," for g, v in groups.items()]
    out += ["];", "const EMOJI_HE = " + json.dumps(words, ensure_ascii=False, separators=(",", ":")) + ";", ""]
    write("emoji.js", "\n".join(out))
    return sum(map(len, groups.values()))


def main():
    used, table = texts(), hebrew()
    used.update({g: "emoji.js" for g in ("Smileys", "People", "Animals & nature", "Food & drink", "Travel & places", "Activities", "Objects", "Symbols", "Flags")})
    # errors the server answers with: whatever the app has Hebrew for and starts in lower case
    errors = {k: v for k, v in table.items() if k[:1].islower() or k.startswith(("Couldn't", "Claude ", "WhatsApp "))}
    # what flows, boxes and the board say is wrong or are called
    for name in ("flows.rs", "desk.rs"):
        src = read("src", name)
        errors.update({s: he for s, he in table.items() if f'"{s}"' in src})
    missing = [(s, f) for s, f in used.items() if s not in table and re.search("[A-Za-z]", s)]
    for s, f in missing:
        print(f"{f}: {s!r}")
    print(len(used), "texts,", len(missing), "without Hebrew")
    if "--missing" in sys.argv:
        return
    lines = {**errors, **{s: table[s] for s in used if s in table}}
    body = "".join(f"  {json.dumps(k, ensure_ascii=False)}: {json.dumps(v, ensure_ascii=False)},\n" for k, v in lines.items())
    write("he.js", '// Made by tools/web_texts.py from src/ui/i18n.rs and tools/web_he.txt.\n"use strict";\nconst HE = {\n' + body + "};\n")
    print(emoji(), "emoji")


if __name__ == "__main__":
    main()
