"""Inspect the complete Git index before publishing. Never print matched content."""
import hashlib
import os
from pathlib import PurePosixPath
import re
import subprocess
import sys

# Each binary was reviewed at these exact bytes. Review provenance before updates.
ASSETS = {
    "assets/invoice-capture.ico": "5c9dc8c0d870d6a197e8113df23a3bcb9edc7a38634a47e64c381cdb3cc7f911",
    "assets/invoice-capture.png": "3a981189ec3509abc916dbf0953f7a28cbf7dc532aefe99feba99e72c5400414",
    "fonts/NotoSansTC-Regular.ttf": "c9ccc29e3af2c7524b17ce40b45ae05d854d52245e266bd680c64bf583884924",
    "tests/fixtures/mock-ocr-fields.png": "25f865494d79ca87490ad8f0c88cf162c83f59c7b68ec019fda355fa6b176c11",
}
TEXT_EXTENSIONS = {".rs", ".md", ".toml", ".yml", ".yaml", ".py", ".sh", ".ps1"}
TEXT_FILES = {".gitignore", "Cargo.lock", "fonts/OFL.txt", "scripts/windows-bundle-files.txt"}
SECRET = re.compile(
    rb"-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----"
    rb"|\b(?:gh[pousr]_[A-Za-z0-9]{32,}|github_pat_[A-Za-z0-9_]{50,}|AKIA[A-Z0-9]{16})\b"
)


def git(*args):
    return subprocess.check_output(["git", *args])


def issue(path, mode, oid):
    if mode not in {b"100644", b"100755"}:
        return "unresolved or non-regular file"
    expected = ASSETS.get(path)
    filename = PurePosixPath(path)
    notice = filename.parent == PurePosixPath("scripts/windows-notices") and re.fullmatch(
        r"[a-z0-9-]+-LICENSE(?:-[A-Z0-9.-]+)?", filename.name
    )
    if not (expected or notice or path in TEXT_FILES or filename.suffix.lower() in TEXT_EXTENSIONS):
        return "unreviewed file type"
    if int(git("cat-file", "-s", oid)) > (16 if expected else 2) * 1024 * 1024:
        return "unexpected file size"
    data = git("cat-file", "blob", oid)
    if expected:
        return None if hashlib.sha256(data).hexdigest() == expected else "asset hash changed"
    try:
        data.decode("utf-8")
    except UnicodeDecodeError:
        return "binary in a text file"
    if b"\0" in data:
        return "binary in a text file"
    if SECRET.search(data):
        return "possible credential"
    return None


def main():
    os.chdir(os.fsdecode(git("rev-parse", "--show-toplevel").rstrip(b"\r\n")))
    ignored = set(git("ls-files", "-ci", "--exclude-from=.gitignore", "-z").split(b"\0"))
    entries = git("ls-files", "--stage", "-z").split(b"\0")
    failures = 0
    for entry in filter(None, entries):
        header, name = entry.split(b"\t", 1)
        mode, oid, stage = header.split()
        path = os.fsdecode(name)
        if stage != b"0":
            reason = "unresolved index entry"
        elif name in ignored:
            reason = "excluded by project ignore rules"
        else:
            reason = issue(path, mode, oid.decode("ascii"))
        if reason:
            print(f"{ascii(path)}: {reason}", file=sys.stderr)
            failures += 1
    if len(entries) == 1:
        print("The index is empty.", file=sys.stderr)
        return 1
    if failures:
        return 1
    print(f"Checked {len(entries) - 1} indexed files. Review text and release contents separately.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
