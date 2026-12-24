"""Writes the licences of everything inside Kestrel into one text file.

    python tools/notices.py THIRD-PARTY-NOTICES.txt           (kestrel.exe)
    python tools/notices.py THIRD-PARTY-NOTICES.txt server    (the server for Linux)

Reads `cargo metadata` and the licence files in cargo's own copies of the libraries. Libraries that
share the same text are listed together. Fails if a library names no licence at all.
"""
import json, os, re, subprocess, sys

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
NAMES = re.compile(r"^(licen[cs]e|copying|notice|unlicense|copyright|patents)", re.I)
SKIP = {"target", "tests", "test", "benches", "examples", "docs", "doc", ".git", "node_modules", "dnn"}


def licence_files(folder, depth=3):
    """The licence files of a library, also of C code it brings along (libopus, libwebp, SQLite…)."""
    for name in sorted(os.listdir(folder)):
        path = os.path.join(folder, name)
        font = os.path.basename(folder) == "fonts" and name.endswith(".txt")  # each font's own licence
        if os.path.isfile(path) and (font or NAMES.match(name)) and not name.lower().endswith((".rs", ".py", ".h", ".c", ".go")):
            yield path
        elif depth and os.path.isdir(path) and name.lower() not in SKIP:
            yield from licence_files(path, depth - 1)


def main(out, server=False):
    cargo = os.environ.get("CARGO", "cargo")
    which = ["--no-default-features", "--features", "server", "--filter-platform", "x86_64-unknown-linux-gnu"] if server else ["--filter-platform", "x86_64-pc-windows-msvc"]
    meta = json.loads(subprocess.run(
        [cargo, "metadata", "--format-version", "1", "--locked", *which],
        cwd=ROOT, check=True, stdout=subprocess.PIPE).stdout)
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    # what ends up in the program: normal dependencies only (not build or test tools)
    seen, todo = set(), [meta["resolve"]["root"]]
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    seen.discard(meta["resolve"]["root"])

    index, texts, bad, plain = [], {}, [], []
    for p in sorted((packages[i] for i in seen), key=lambda p: (p["name"], p["version"])):
        if not (p["license"] or p["license_file"]):
            bad.append(p["name"])
        who = f'{p["name"]} {p["version"]}'
        index.append(f'{who}  ·  {p["license"] or "see below"}  ·  {p["repository"] or "https://crates.io/crates/" + p["name"]}')
        found = list(licence_files(os.path.dirname(p["manifest_path"])))
        if not found:
            plain.append(f'{who} ({p["license"]}; {", ".join(p["authors"]) or "its contributors"})')
        for path in found:
            with open(path, encoding="utf-8", errors="replace") as f:
                text = f.read().replace("\r\n", "\n").strip()
            if text:
                texts.setdefault(text, []).append(who)
    if bad:
        sys.exit("no licence: " + ", ".join(bad))
    extra = os.path.join(ROOT, "tools", "notices-extra.txt")
    with open(extra, encoding="utf-8") as f:
        extra = f.read().strip()
    line = "\n\n" + "=" * 100 + "\n"
    body = [f"Kestrel is made with these {len(index)} open-source libraries, and with the work named at the end.\n\n" + "\n".join(index)]
    body += [", ".join(dict.fromkeys(who)) + "\n" + "-" * 100 + "\n" + text for text, who in texts.items()]
    body.append("These libraries came without a licence file. They use the standard text of the licence named here,\n"
                "which is printed in this file for other libraries:\n\n" + "\n".join(plain))
    body.append(extra)
    with open(out, "w", encoding="utf-8", newline="\r\n") as f:
        f.write(line.join(body) + "\n")
    print(f"{len(index)} libraries, {len(texts)} different licence texts, {os.path.getsize(out) // 1024} KB")


if __name__ == "__main__":
    main(sys.argv[1], "server" in sys.argv[2:])
