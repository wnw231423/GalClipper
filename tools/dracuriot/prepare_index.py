"""Prepare galc's private index from an installed Steam copy of DRACU-RIOT!."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from urllib.request import urlopen
import zipfile
import zlib


# Only format definitions, filename mappings and readers are downloaded.
# All dialogue is obtained from the user's own archives.
ASSETS = {
    "readers.zip": (
        "https://github.com/MLChinoo/GARbro/releases/download/latest/GARbro-latest.zip",
        "fbb835c06bee538db8af6412cf0798ccdc5f271f3bf7a2a0e6efee281141ae40",
    ),
    "Formats.dat": (
        "https://raw.githubusercontent.com/nanami5270/GARbro-Mod/009c09de1ba67754d9aa8a580a7b2e21a1831cd6/ArcFormats/Resources/Formats.dat",
        "3f54faeb70139558a6d20e7e5b7dd98baaa3adc87cac6dce1cdb89f0c608225b",
    ),
    "names.lst": (
        "https://raw.githubusercontent.com/2778995958/gal_tachie_ai/aafb28aedb58a6c9c447ab7e2139e532260ce98e/yuzu/HxNames-DR.lst",
        "3cc624bb8ba1f1bdc8b1a694d8ca856644ab47822cd8a9c6ab578054bcaad3cc",
    ),
    "nrbf.whl": (
        "https://files.pythonhosted.org/packages/7d/07/80af583b8db0ab2887dbf6d625184e37ec844f52dd3f0ed531d76429e1ab/nrbf-0.1.2-py3-none-any.whl",
        "e3fd1c0b9cfc3e7025f94b37bbea1afcef4b81b153f82d66764f4e47f680c994",
    ),
}


def fetch(cache, name):
    url, digest = ASSETS[name]
    path = cache / name
    if path.is_file() and hashlib.sha256(path.read_bytes()).hexdigest() == digest:
        return path
    with tempfile.NamedTemporaryFile(dir=cache, delete=False) as fp:
        temporary = Path(fp.name)
    try:
        with urlopen(url, timeout=90) as source, temporary.open("wb") as output:
            shutil.copyfileobj(source, output)
        if hashlib.sha256(temporary.read_bytes()).hexdigest() != digest:
            raise ValueError(f"SHA-256 mismatch for {name}")
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)
    return path


def find_csc_compiler():
    candidates = [
        Path(r"C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe"),
        Path(r"C:\Windows\Microsoft.NET\Framework\v4.0.30319\csc.exe"),
    ]
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    raise FileNotFoundError("Missing .NET Framework v4 csc.exe compiler required for Xp3SceneExtractor.cs")


def compile_and_run_extractor(game_dir: Path, work_dir: Path):
    reader_dir = work_dir / "reader"
    extractor_cs = Path(__file__).with_name("Xp3SceneExtractor.cs")
    extractor_exe = reader_dir / "Xp3SceneExtractor.exe"
    csc = find_csc_compiler()
    subprocess.run(
        [
            str(csc),
            "/nologo",
            "/target:exe",
            "/optimize+",
            f"/out:{extractor_exe}",
            f"/reference:{reader_dir / 'GameRes.dll'}",
            f"/reference:{reader_dir / 'ArcFormats.dll'}",
            "/reference:System.Web.Extensions.dll",
            str(extractor_cs),
        ],
        check=True,
    )
    subprocess.run([str(extractor_exe), str(game_dir), str(work_dir)], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("game", type=Path, help="installed game directory containing data.xp3")
    parser.add_argument("--galc", default="galc", help="galc executable")
    parser.add_argument(
        "--tools-cache",
        type=Path,
        default=Path(os.environ["LOCALAPPDATA"]) / "GalClipper" / "readers",
    )
    args = parser.parse_args()
    if not (args.game / "data.xp3").is_file():
        parser.error("game directory must contain data.xp3")
    cache = args.tools_cache.resolve()
    cache.mkdir(parents=True, exist_ok=True)
    assets = {name: fetch(cache, name) for name in ASSETS}
    sys.path.insert(0, str(assets["nrbf.whl"]))
    import nrbf  # pure-data NRBF decoder, no .NET object instantiation

    db = nrbf.loads(zlib.decompress(assets["Formats.dat"].read_bytes()[12:]))
    profile = db["SchemeMap"]["XP3"]["KnownSchemes"]["Dracu-Riot! [Steam]"]
    with tempfile.TemporaryDirectory(prefix="galc-scn-") as work_dir:
        work = Path(work_dir)
        with zipfile.ZipFile(assets["readers.zip"]) as archive:
            archive.extractall(work / "reader")
        (work / "profile.json").write_text(json.dumps(profile), encoding="ascii")
        names = assets["names.lst"].read_text(encoding="utf-8-sig").splitlines()
        mapping = [line for line in names if line.lower().endswith(".scn")]
        (work / "reader/GameData/dracu-scenes.lst").write_text("\n".join(mapping), encoding="utf-8")
        (work / "scenes").mkdir()
        compile_and_run_extractor(args.game.resolve(), work)
        subprocess.run([args.galc, "index", str(work / "scenes"), "--adapter", "dracuriot"], check=True)


if __name__ == "__main__":
    main()
