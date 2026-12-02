"""Prepare verified local OCR assets for the Windows x64 offline distribution."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
from tempfile import TemporaryDirectory
import time
from urllib.error import URLError
from urllib.request import HTTPRedirectHandler, build_opener
from zipfile import ZipFile


NUGET = "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.24.2/microsoft.ml.onnxruntime.1.24.2.nupkg"
NUGET_SHA = "782564d3d68e87269ea1812cc94710ad06fe014faf093f01a6f89d0bd58719d3"
DET = "https://huggingface.co/PaddlePaddle/PP-OCRv6_small_det_onnx/resolve/28fe5895c24fd108c19eb3e8479f4ab385fbfc62/"
REC = "https://huggingface.co/PaddlePaddle/PP-OCRv6_small_rec_onnx/resolve/b8f84f0b80c529de40b4fbb3544b84fa7233a513/"
DICT = "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0/ppocrv6_dict.txt"
APACHE = "https://www.apache.org/licenses/LICENSE-2.0.txt"
FILES = (
    ("models/pp-ocrv6_small_det.onnx", DET + "inference.onnx", "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e", 9880512),
    ("models/pp-ocrv6_small_rec.onnx", REC + "inference.onnx", "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634", 21159378),
    ("models/ppocrv6_dict.txt", DICT, "b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d", 74947),
    ("licenses/runtime/Paddle-Apache-2.0.txt", APACHE, "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30", 11358),
)
ORT_MEMBERS = (
    ("runtimes/win-x64/native/onnxruntime.dll", "models/onnxruntime.dll", "114947d633e6844ce3c4b51ef6678f776628571d08a5763859c61642c8dcca9c", 14148680),
    ("runtimes/win-x64/native/onnxruntime_providers_shared.dll", "models/onnxruntime_providers_shared.dll", "c10763a3764f5c292072533560c341565be64f38fd2807ed5035cd177d3bbb26", 22048),
    ("LICENSE", "licenses/runtime/ONNX-Runtime-MIT.txt", "c250d6278f0b47a6439fb7592b08b58a55eb9f535aa49a1db63211c3f982b674", 1094),
    ("ThirdPartyNotices.txt", "licenses/runtime/ONNX-Runtime-ThirdPartyNotices.txt", "fb0af774b4d7cffc5b9d046f2aaeade2f37df2f80abf8033c95dfffcc77a8866", 331175),
    ("Privacy.md", "licenses/runtime/ONNX-Runtime-Privacy.md", "bfb7712b075f3f07e3ebee5dc2a296d1de32dbf71ad28663f73d1538cb6c3b08", 2490),
)
VC_DLLS = ("msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll")
REDIST_LIST = "https://learn.microsoft.com/en-us/visualstudio/releases/2022/redistribution#visual-c-runtime-files"
YAML_SHA = "ab078671bb49f06228eadccd34f1bb501e157f7a047095ffb943ba81512c77d1"


class HttpsRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if not newurl.lower().startswith("https://"):
            raise ValueError("Dependency source redirected away from HTTPS")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def copy_verified(stream, dest, digest, size):
    checksum = hashlib.sha256()
    total = 0
    with dest.open("wb") as output:
        while chunk := stream.read(1024 * 1024):
            total += len(chunk)
            if total > size:
                raise ValueError(f"{dest.name} exceeds its pinned size")
            checksum.update(chunk)
            output.write(chunk)
    if total != size or checksum.hexdigest() != digest:
        raise ValueError(f"Size or SHA-256 mismatch for {dest.name}")


def download(url, dest, digest, size):
    for attempt in range(3):
        try:
            with build_opener(HttpsRedirect()).open(url, timeout=60) as response:
                copy_verified(response, dest, digest, size)
            return
        except (URLError, TimeoutError, ConnectionError):
            if attempt == 2:
                raise
            time.sleep(2 ** attempt)


def verify_x64_dll(path):
    with path.open("rb") as f:
        if f.read(2) != b"MZ":
            raise ValueError(f"Missing executable header in {path.name}")
        f.seek(0x3c)
        offset, = struct.unpack("<I", f.read(4))
        f.seek(offset)
        header = f.read(26)
    if (len(header) != 26 or header[:6] != b"PE\0\0\x64\x86"
            or header[24:26] != b"\x0b\x02"
            or not struct.unpack_from("<H", header, 22)[0] & 0x2000):
        raise ValueError(f"Expected a Windows x64 PE32+ DLL for {path.name}")


def check_dictionary(config, dictionary):
    # This pinned YAML uses plain and single-quoted one-character list entries.
    lines = config.read_text(encoding="utf-8").split("  character_dict:\n", 1)[1].splitlines()
    chars = []
    for line in lines:
        value = line.removeprefix("  - ")
        if value.startswith("'") and value.endswith("'"):
            value = value[1:-1].replace("''", "'")
        if len(value) != 1:
            raise ValueError("Unexpected entry in Paddle character_dict")
        chars.append(value)
    if len(chars) != 18708 or ("\n".join(chars) + "\n").encode() != dictionary.read_bytes():
        raise ValueError("OAR dictionary differs from Paddle recognition metadata")


def stage_vc(output):
    if os.name != "nt":
        raise ValueError("Run on Windows with Visual Studio 2022, or use --skip-vc-redist for inspection")
    vswhere = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer/vswhere.exe"
    install = subprocess.check_output(
        [vswhere, "-latest", "-products", "*", "-version", "[17.0,18.0)",
         "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
         "-property", "installationPath", "-utf8"], encoding="utf-8-sig",
    ).strip()
    if not install or not Path(install).is_absolute():
        raise ValueError("Visual Studio 2022 with the x64 C++ tools is required")
    redist = Path(install) / "VC/Redist/MSVC"
    versions = sorted((p for p in redist.iterdir() if re.fullmatch(r"14\.\d+\.\d+", p.name)),
                      key=lambda p: tuple(map(int, p.name.split("."))), reverse=True)
    crt = next((p / "x64/Microsoft.VC143.CRT" for p in versions
                if (p / "x64/Microsoft.VC143.CRT").is_dir()), None)
    if crt is None:
        raise ValueError("No release x64 Microsoft.VC143.CRT found under Visual Studio Redist")
    powershell = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    inspect = """
$ErrorActionPreference = 'Stop'
$v = [Diagnostics.FileVersionInfo]::GetVersionInfo($env:INVOICE_CRT_FILE)
@{company=$v.CompanyName;version=('{0}.{1}.{2}.{3}' -f $v.FileMajorPart,$v.FileMinorPart,$v.FileBuildPart,$v.FilePrivatePart)} | ConvertTo-Json -Compress
"""
    records = []
    release = crt.parent.parent.name
    for name in VC_DLLS:
        src = crt / name
        if not 0 < src.stat().st_size < 10 * 1024 * 1024:
            raise ValueError(f"Unexpected redistributable size for {name}")
        dest = output / name
        shutil.copyfile(src, dest)
        verify_x64_dll(dest)
        info = json.loads(subprocess.check_output(
            [powershell, "-NoProfile", "-NonInteractive", "-Command", inspect],
            env={**os.environ, "INVOICE_CRT_FILE": str(dest)}, text=True))
        if info["company"] != "Microsoft Corporation" or info["version"].split(".")[:2] != release.split(".")[:2]:
            raise ValueError(f"Unexpected company or VC runtime file version for {name}")
        sha = hashlib.sha256(dest.read_bytes()).hexdigest()
        records.append(f"{name} | {info['version']} | {sha} | VC/Redist/MSVC/{release}/x64/Microsoft.VC143.CRT/{name}")
    return records


def prepare(staging, skip_vc):
    staging.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=staging, prefix=".runtime-") as tmp:
        work = Path(tmp).resolve()
        output = work / "verified"
        (output / "models").mkdir(parents=True)
        notices = output / "licenses/runtime"
        notices.mkdir(parents=True)
        vc = [] if skip_vc else stage_vc(output)
        package = work / "runtime.nupkg"
        download(NUGET, package, NUGET_SHA, 124756536)
        records = []
        with ZipFile(package) as archive:
            for member, rel, digest, size in ORT_MEMBERS:
                dest = output / rel
                with archive.open(member) as stream:
                    copy_verified(stream, dest, digest, size)
                if dest.suffix == ".dll":
                    verify_x64_dll(dest)
                records.append(f"{rel} | {digest} | NuGet: {member}")
        for rel, url, digest, size in FILES:
            download(url, output / rel, digest, size)
            records.append(f"{rel} | {digest} | {url}")
        yaml = work / "inference.yml"
        download(REC + "inference.yml", yaml, YAML_SHA, 150579)
        check_dictionary(yaml, output / "models/ppocrv6_dict.txt")
        notice = [
            "Microsoft ONNX Runtime CPU 1.24.2 | Microsoft Corporation | MIT",
            f"{NUGET} | SHA-256 {NUGET_SHA}",
            "Microsoft source commit: 058787ceead760166e3c50a0a4cba8a833a6f53f",
            "See ONNX-Runtime-MIT.txt, ONNX-Runtime-ThirdPartyNotices.txt and ONNX-Runtime-Privacy.md.",
            "",
            "PP-OCRv6 small ONNX detection and recognition weights | PaddlePaddle | Apache-2.0",
            DET.replace("/resolve/", "/tree/"), REC.replace("/resolve/", "/tree/"),
            "ppocrv6_dict.txt is a UTF-8 LF list extracted from the 18,708 Paddle recognition labels.",
            f"Original PostProcess.character_dict: {REC}inference.yml | SHA-256 {YAML_SHA}",
            "See Paddle-Apache-2.0.txt.", "", "Files | SHA-256 | Source", *records,
        ]
        if vc:
            notice.extend(["", "Microsoft Visual C++ 2015-2022 Runtime | Microsoft Corporation",
                           "Unmodified distributable code from Visual Studio 2022, subject to the publisher's applicable Visual Studio license terms.",
                           "https://visualstudio.microsoft.com/license-terms/", REDIST_LIST,
                           "File | File version | SHA-256 | Visual Studio installation-relative path", *vc])
        (notices / "SOURCES.txt").write_text("\n".join(notice) + "\n", encoding="utf-8")
        for src in sorted(output.rglob("*")):
            if src.is_file():
                dest = staging / src.relative_to(output)
                dest.parent.mkdir(parents=True, exist_ok=True)
                os.replace(src, dest)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("staging_dir", type=Path)
    parser.add_argument("--skip-vc-redist", action="store_true", help="Inspect public assets only; omit the VC runtime required for release")
    args = parser.parse_args()
    prepare(args.staging_dir, args.skip_vc_redist)
