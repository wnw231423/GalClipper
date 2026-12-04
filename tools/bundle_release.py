"""Sync standalone bundled dependencies and package a self-contained GalClipper release."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess


REPO_ROOT = Path(__file__).resolve().parents[1]
REPO_FFMPEG = REPO_ROOT / "deps" / "ffmpeg" / "ffmpeg.exe"


def find_source_ffmpeg(explicit: Path | None) -> Path:
    if explicit is not None:
        if not explicit.is_file():
            raise FileNotFoundError(f"FFmpeg binary not found: {explicit}")
        return explicit.resolve()

    if REPO_FFMPEG.is_file():
        return REPO_FFMPEG

    scoop_candidate = Path.home() / "scoop" / "apps" / "ffmpeg" / "current" / "bin" / "ffmpeg.exe"
    if scoop_candidate.is_file():
        return scoop_candidate

    which = shutil.which("ffmpeg")
    if which:
        candidate = Path(which)
        # Skip tiny scoop shims when the real binary sits nearby.
        if candidate.stat().st_size > 2 * 1024 * 1024:
            return candidate
    raise FileNotFoundError(
        "Could not locate a standalone static ffmpeg.exe; pass --ffmpeg <path> explicitly."
    )


def sync_deps(ffmpeg_src: Path) -> None:
    targets = [REPO_FFMPEG]
    local_appdata = os.environ.get("LOCALAPPDATA")
    if local_appdata:
        targets.append(Path(local_appdata) / "GalClipper" / "deps" / "ffmpeg" / "ffmpeg.exe")

    for target in targets:
        target.parent.mkdir(parents=True, exist_ok=True)
        if target.resolve() == ffmpeg_src.resolve():
            print(f"[deps] already present: {target}")
            continue
        shutil.copy2(ffmpeg_src, target)
        print(f"[deps] synced ffmpeg.exe -> {target} ({target.stat().st_size} bytes)")


def package_release(ffmpeg_src: Path, output_dir: Path) -> None:
    subprocess.run(
        [
            "cargo",
            "build",
            "--release",
            "--offline",
            "--bin",
            "galc",
            "--bin",
            "galc-gui",
        ],
        cwd=REPO_ROOT,
        check=True,
    )
    release_dir = REPO_ROOT / "target" / "release"
    if output_dir.exists():
        shutil.rmtree(output_dir)
    deps_ffmpeg_dir = output_dir / "deps" / "ffmpeg"
    deps_ffmpeg_dir.mkdir(parents=True, exist_ok=True)

    shutil.copy2(release_dir / "galc.exe", output_dir / "galc.exe")
    shutil.copy2(release_dir / "galc-gui.exe", output_dir / "galc-gui.exe")
    shutil.copy2(ffmpeg_src, deps_ffmpeg_dir / "ffmpeg.exe")

    (output_dir / "README.txt").write_text(
        "GalClipper Portable Release\n"
        "===========================\n\n"
        "- galc-gui.exe : Windows desktop GUI (double-click to launch)\n"
        "- galc.exe     : CLI tool\n"
        "- deps/ffmpeg/ffmpeg.exe : bundled standalone FFmpeg (no global PATH required)\n",
        encoding="utf-8",
    )
    print(f"[package] created portable release at {output_dir}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ffmpeg", type=Path, help="explicit path to standalone ffmpeg.exe")
    parser.add_argument("--sync-deps", action="store_true", help="sync ffmpeg.exe to deps/ and LOCALAPPDATA")
    parser.add_argument("--package", action="store_true", help="build release binaries and assemble dist bundle")
    parser.add_argument(
        "--out",
        type=Path,
        default=REPO_ROOT / "dist" / "GalClipper-win64",
        help="output portable directory when --package is passed",
    )
    args = parser.parse_args()
    if not args.sync_deps and not args.package:
        args.sync_deps = True
    src = find_source_ffmpeg(args.ffmpeg)
    if args.sync_deps:
        sync_deps(src)
    if args.package:
        package_release(src, args.out.resolve())


if __name__ == "__main__":
    main()
