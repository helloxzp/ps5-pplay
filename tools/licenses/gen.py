#!/usr/bin/env python3
"""Writes apps/licenses/licenses.json: the licence texts of everything the apps ship.

Run from the repo root after a dependency change: `python3 tools/licenses/gen.py`.

Rust crates linked into ffi come from `cargo tree` per app target, with each crate's own
licence files from its source package. Packages that share an identical licence text are
grouped, so the file stays small. Sparkle (Mac only) and the Android libraries are listed by
hand below; update them when apps/apple/project.yml or the Android build changes.
"""

import glob
import json
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT = os.path.join(ROOT, "apps", "licenses", "licenses.json")
HERE = os.path.dirname(os.path.abspath(__file__))

# App target triples and the platforms each one ships on.
TARGETS = {
    "aarch64-apple-darwin": "mac",
    "aarch64-apple-ios": "ipad",
    "aarch64-linux-android": "android",
}
LICENSE_GLOBS = ("LICENSE*", "LICENCE*", "COPYING*", "NOTICE*", "UNLICENSE*")
# Native code a crate bundles that carries its own licence file.
BUNDLED = {"opusic-sys": [("libopus", "opus/COPYING")]}


def run(args):
    return subprocess.run(args, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def shipped_crates():
    """{(name, version): set of platforms} for crates linked into ffi, workspace excluded."""
    crates = {}
    for triple, platform in TARGETS.items():
        out = run(["cargo", "tree", "-p", "ffi", "--locked", "--target", triple,
                   "-e", "normal,no-proc-macro", "--prefix", "none", "-f", "{p}"])
        for line in out.splitlines():
            parts = line.split()
            if len(parts) < 2 or "(/" in line:
                continue  # workspace member (path dependency)
            crates.setdefault((parts[0], parts[1].lstrip("v")), set()).add(platform)
    return crates


def crate_dirs():
    meta = json.loads(run(["cargo", "metadata", "--format-version", "1", "--locked"]))
    return {(p["name"], p["version"]): p for p in meta["packages"]}


def standard_text(package):
    """For a crate that ships no licence file: the standard text of a licence it offers.

    Apache-2.0 first (no copyright line to fill in), then MIT with the crate's authors,
    then MPL-2.0 with where the source is.
    """
    def read(name):
        with open(os.path.join(HERE, name), encoding="utf-8") as fh:
            return fh.read().strip()

    offered = (package.get("license") or "").replace("(", " ").replace(")", " ").split()
    if "Apache-2.0" in offered:
        return read("apache-2.0.txt")
    if "MIT" in offered:
        holder = ", ".join(a.split(" <")[0] for a in package["authors"]) or \
            f"the {package['name']} contributors"
        return f"MIT License\n\nCopyright (c) {holder}\n\n" + read("mit-body.txt")
    if "MPL-2.0" in offered:
        return f"Source code: {package.get('repository')}\n\n" + read("mpl-2.0.txt")
    return ""


def license_text(directory):
    files = sorted({f for g in LICENSE_GLOBS for f in glob.glob(os.path.join(directory, g))})
    texts = []
    for f in files:
        if os.path.isfile(f):
            with open(f, encoding="utf-8", errors="replace") as fh:
                texts.append(fh.read().strip())
    return "\n\n".join(texts)


def main():
    dirs = crate_dirs()
    groups = {}  # text -> {"packages": [...], "platforms": set}

    def add(package, text, platforms):
        g = groups.setdefault(text, {"packages": [], "platforms": set()})
        g["packages"].append(package)
        g["platforms"] |= set(platforms)

    missing = []
    for (name, version), platforms in sorted(shipped_crates().items()):
        package = dirs[(name, version)]
        directory = os.path.dirname(package["manifest_path"])
        text = license_text(directory) or standard_text(package)
        if not text:
            missing.append(f"{name} {version} ({package.get('license')})")
            continue
        add(f"{name} {version}", text, platforms)
        for title, rel in BUNDLED.get(name, []):
            with open(os.path.join(directory, rel), encoding="utf-8") as fh:
                add(title, fh.read().strip(), platforms)

    with open(os.path.join(HERE, "extra.json"), encoding="utf-8") as fh:
        for extra in json.load(fh):
            with open(os.path.join(HERE, extra["file"]), encoding="utf-8") as lf:
                add(extra["package"], lf.read().strip(), extra["platforms"])

    if missing:
        sys.exit("no licence file found for: " + ", ".join(missing))

    entries = [{"packages": sorted(g["packages"], key=str.lower),
                "platforms": sorted(g["platforms"]), "text": text}
               for text, g in groups.items()]
    entries.sort(key=lambda e: e["packages"][0].lower())
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, "w", encoding="utf-8") as fh:
        json.dump(entries, fh, indent=1, ensure_ascii=False)
        fh.write("\n")
    print(f"{OUT}: {sum(len(e['packages']) for e in entries)} packages, {len(entries)} texts")


if __name__ == "__main__":
    main()
