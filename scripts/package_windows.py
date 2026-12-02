"""Assemble the Windows x64 preview from an already built application."""

import argparse
import hashlib
import io
import json
import os
import re
import shutil
import struct
import subprocess
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile


ROOT = Path(__file__).resolve().parents[1]
EXE = "InvoiceCapture.exe"
ARCHIVE = "InvoiceCapture-windows-x64-preview.zip"
OFFLINE_EXE = "InvoiceCapture-Offline.exe"
LAYOUT = ROOT / "scripts/windows-bundle-files.txt"
MAGIC = b"InvoiceBundleV01"
MAX_PAYLOAD = 400 * 1024 * 1024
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


# System DLLs used by the Windows builds. UCRT API sets ship with Windows 10/11.
# A new import needs review before it can enter a release.
SYSTEM_DLLS = set("""
    advapi32.dll bcrypt.dll bcryptprimitives.dll comctl32.dll dbghelp.dll dwmapi.dll dxgi.dll
    gdi32.dll imm32.dll kernel32.dll kernelbase.dll msvcrt.dll ntdll.dll ole32.dll
    oleaut32.dll opengl32.dll setupapi.dll shell32.dll shlwapi.dll ucrtbase.dll
    uiautomationcore.dll user32.dll userenv.dll uxtheme.dll ws2_32.dll
""".split())


def imported_dlls(path):
    tool = shutil.which("llvm-readobj")
    if not tool and os.name == "nt":
        llvm = Path(os.environ["ProgramFiles"]) / "LLVM/bin/llvm-readobj.exe"
        if llvm.is_file():
            tool = str(llvm)
    if tool:
        command = [tool, "--coff-imports", path]
        label = "Name:"
    else:
        command = [shutil.which("objdump") or "x86_64-w64-mingw32-objdump", "-p", path]
        label = "DLL Name:"
    headers = subprocess.check_output(command, text=True, errors="replace")
    names = set(re.findall(rf"^\s*{label} ([^\s]+\.dll)\s*$", headers.lower(), re.I | re.M))
    if not names:
        raise ValueError(f"No DLL import records found for {path.name}")
    return names


def verify_dependencies(launcher, application, runtime, ffmpeg):
    # The bootstrap process starts before any app-local DLL has been unpacked.
    dll_names = [name for name in LAYOUT.read_text(encoding="ascii").splitlines() if name.endswith(".dll")]
    local = {Path(name).name.lower() for name in dll_names}
    for path in (launcher, application, ffmpeg / "ffmpeg.exe", *(runtime / name for name in dll_names)):
        allowed = SYSTEM_DLLS if path == launcher else SYSTEM_DLLS | local
        imports = imported_dlls(path)
        missing = sorted(name for name in imports if name not in allowed and not name.startswith("api-ms-win-"))
        if missing:
            raise ValueError(f"{path.name} needs undeployed DLLs: {', '.join(missing)}")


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


def write_offline_executable(output, launcher, archive):
    """Append size-prefixed files in the launcher's compiled-in layout."""
    layout = LAYOUT.read_text(encoding="ascii").splitlines()
    with ZipFile(archive) as portable:
        lengths = [portable.getinfo(name).file_size for name in layout]
        if not all(lengths) or sum(lengths) + 40 * len(layout) > MAX_PAYLOAD:
            raise ValueError("Bundle payload is empty or exceeds the launcher limit")
        temporary = output.with_suffix(".partial")
        try:
            with temporary.open("wb") as destination, launcher.open("rb") as stub:
                shutil.copyfileobj(stub, destination)
                start = destination.tell()
                for name, length in zip(layout, lengths, strict=True):
                    destination.write(struct.pack("<Q", length))
                    with portable.open(name) as source:
                        destination.write(hashlib.file_digest(source, "sha256").digest())
                    with portable.open(name) as source:
                        shutil.copyfileobj(source, destination)
                destination.write(struct.pack("<Q", start))
                destination.write(MAGIC)
            temporary.replace(output)
        finally:
            temporary.unlink(missing_ok=True)


def add_offline_files(archive, runtime, ffmpeg):
    archive.write(ffmpeg / "ffmpeg.exe", "ffmpeg.exe")
    for name in LAYOUT.read_text(encoding="ascii").splitlines():
        if name.startswith("models/") or name.endswith(".dll"):
            archive.write(runtime / name, name)
    for name in ("ffmpeg-LICENSE.txt", "ffmpeg-BUILD.txt", "zlib-LICENSE.txt"):
        archive.write(ffmpeg / name, f"licenses/ffmpeg/{name}")
    # Runtime notices are curated by prepare_windows_runtime.py in a new staging directory.
    for notice in sorted((runtime / "licenses/runtime").iterdir()):
        if not notice.is_file() or notice.suffix.lower() not in {".txt", ".md"}:
            raise ValueError(f"Unexpected runtime notice: {notice.name}")
        archive.write(notice, f"licenses/runtime/{notice.name}")


def add_combined_notices(path):
    # Reopen the archive so Windows paths come from the normalized ZIP directory.
    with ZipFile(path, "a", compression=ZIP_DEFLATED) as archive, io.BytesIO() as combined:
        combined.write(b"InvoiceCapture distribution notices\n")
        combined.write(b"Exact FFmpeg and zlib source archives accompany this release.\n")
        combined.write(b"https://github.com/yung13yubabie/invoice-capture/releases\n")
        for name in archive.namelist():
            if name.startswith("licenses/"):
                combined.write(f"\n========== {name} ==========\n".encode())
                with archive.open(name) as source:
                    shutil.copyfileobj(source, combined)
        archive.writestr("THIRD-PARTY-NOTICES.txt", combined.getvalue())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", required=True, type=Path)
    parser.add_argument("--launcher", required=True, type=Path)
    parser.add_argument("--runtime", required=True, type=Path)
    parser.add_argument("--ffmpeg", required=True, type=Path)
    parser.add_argument("--target", required=True, choices=(
        "x86_64-pc-windows-msvc", "x86_64-pc-windows-gnu",
    ))
    args = parser.parse_args()
    verify_executable(args.exe)
    verify_executable(args.launcher)
    verify_dependencies(args.launcher, args.exe, args.runtime, args.ffmpeg)

    output = ROOT / "dist"
    output.mkdir(exist_ok=True)
    shutil.copyfile(ROOT / NOTES, output / NOTES)

    with ZipFile(output / ARCHIVE, "w", compression=ZIP_DEFLATED, strict_timestamps=False) as archive:
        archive.write(args.exe, EXE)
        archive.write(ROOT / NOTES, NOTES)
        for name in ("fonts/NotoSansTC-Regular.ttf", "fonts/OFL.txt"):
            archive.write(ROOT / name, name)
        add_dependency_notices(archive, args.target)
        add_offline_files(archive, args.runtime, args.ffmpeg)

    add_combined_notices(output / ARCHIVE)
    write_offline_executable(output / OFFLINE_EXE, args.launcher, output / ARCHIVE)
    verify_executable(output / OFFLINE_EXE)
    source_names = ("ffmpeg-source.tar.xz", "zlib-source.tar.gz")
    for name in source_names:
        shutil.copyfile(args.ffmpeg / name, output / name)

    checksums = "".join(f"{sha256(output / name)}  {name}\n" for name in (OFFLINE_EXE, ARCHIVE, *source_names))
    (output / "SHA256SUMS.txt").write_text(checksums, encoding="ascii", newline="\n")


if __name__ == "__main__":
    main()
