"""Assemble the Windows x64 preview from an already built application."""

import argparse
import hashlib
import json
import shutil
import struct
import subprocess
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile


ROOT = Path(__file__).resolve().parents[1]
EXE = "InvoiceCapture.exe"
ARCHIVE = "InvoiceCapture-windows-x64-preview.zip"
NOTES = "WINDOWS-PREVIEW.md"
UPSTREAM_NOTICES = (
    "SOURCES.md",
    "accesskit-LICENSE-APACHE",
    "accesskit-LICENSE-MIT",
    "clipboard-win-LICENSE",
    "egui-LICENSE-MIT",
    "profiling-LICENSE-MIT",
    "zune-LICENSE-ZLIB",
)


def verify_executable(path):
    with path.open("rb") as binary:
        if binary.read(2) != b"MZ":
            raise ValueError(f"{path} has no DOS executable header")
        binary.seek(0x3C)
        pe_offset = int.from_bytes(binary.read(4), "little")
        binary.seek(pe_offset)
        header = binary.read(24 + 136)

    if len(header) != 160 or header[:4] != b"PE\0\0":
        raise ValueError(f"{path} has no PE header")
    machine = struct.unpack_from("<H", header, 4)[0]
    magic = struct.unpack_from("<H", header, 24)[0]
    subsystem = struct.unpack_from("<H", header, 24 + 68)[0]
    resources_rva, resources_size = struct.unpack_from("<II", header, 24 + 128)
    if (machine, magic, subsystem) != (0x8664, 0x20B, 2):
        raise ValueError(f"{path} is not a Windows x64 GUI executable")
    if not resources_rva or not resources_size:
        raise ValueError(f"{path} has no PE resources")


def sha256(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def add_dependency_notices(archive, target):
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--all-features", "--format-version",
         "1", "--filter-platform", target],
        cwd=ROOT,
    ))
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    pending = [metadata["resolve"]["root"]]
    included = set()
    while pending:
        package_id = pending.pop()
        if package_id in included:
            continue
        included.add(package_id)
        for dependency in nodes[package_id]["deps"]:
            if any(kind["kind"] is None for kind in dependency["dep_kinds"]):
                pending.append(dependency["pkg"])

    notices = []
    for package_id in sorted(included):
        package = packages[package_id]
        if not package["source"]:
            continue
        name = f"{package['name']}-{package['version']}"
        notices.append(f"{name} | {package['license']} | {package['repository'] or package['source']}")
        source = Path(package["manifest_path"]).parent
        license_paths = (
            path for path in source.rglob("*")
            if path.is_file() and path.suffix.lower() in {"", ".txt", ".md"}
            and (
                path.name.lower().startswith(
                    ("license", "licence", "copying", "copyright", "notice", "unlicense", "ofl", "ufl")
                )
                or path.name in {"Hack-Regular.txt", "emoji-icon-font-mit-license.txt"}
            )
        )
        for path in sorted(license_paths):
            archive.write(path, f"licenses/crates/{name}/{path.relative_to(source).as_posix()}")

    archive.writestr("licenses/CRATES.txt", "\n".join(notices) + "\n")
    for name in UPSTREAM_NOTICES:
        archive.write(ROOT / "scripts/windows-notices" / name, f"licenses/upstream/{name}")

    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], cwd=ROOT, text=True).strip())
    rust_docs = sysroot / "share/doc/rust"
    for path in sorted((*rust_docs.glob("COPYRIGHT*.html"), *rust_docs.glob("licenses/*.txt"))):
        archive.write(path, f"licenses/rust/{path.relative_to(rust_docs).as_posix()}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", required=True, type=Path)
    parser.add_argument("--target", required=True, choices=(
        "x86_64-pc-windows-msvc", "x86_64-pc-windows-gnu",
    ))
    args = parser.parse_args()
    verify_executable(args.exe)

    output = ROOT / "dist"
    output.mkdir(exist_ok=True)
    shipped_exe = output / EXE
    if args.exe.resolve() != shipped_exe.resolve():
        shutil.copyfile(args.exe, shipped_exe)
    shutil.copyfile(ROOT / NOTES, output / NOTES)

    with ZipFile(output / ARCHIVE, "w", compression=ZIP_DEFLATED, strict_timestamps=False) as archive:
        archive.write(shipped_exe, EXE)
        archive.write(ROOT / NOTES, NOTES)
        for name in ("fonts/NotoSansTC-Regular.ttf", "fonts/OFL.txt"):
            archive.write(ROOT / name, name)
        add_dependency_notices(archive, args.target)

    checksums = "".join(f"{sha256(output / name)}  {name}\n" for name in (EXE, ARCHIVE))
    (output / "SHA256SUMS.txt").write_text(checksums, encoding="ascii", newline="\n")


if __name__ == "__main__":
    main()
