"""The Linux end of remote.sh: builds Windows programs from freshly sent sources.

usage: remote_build.py <incoming> <copy> <cargo command...>

Runs in the folder that holds `winlibs/x64` (the import libraries of the Windows SDK and the static
C runtime, names in lower case), `shaders` (the .cso files of gpui_renderer_d3d11) and `bin/clang-cl`.
The programs and Cargo.lock go to stdout as a compressed tar, messages to stderr.
"""

import filecmp
import json
import os
import shutil
import subprocess
import sys
import tarfile
from pathlib import Path

TARGET = "x86_64-pc-windows-msvc"
LEAST_FREE_GB = 3


def files_in(folder: Path) -> set[Path]:
    return {path.relative_to(folder) for path in folder.rglob("*") if path.is_file()}


def mirror(incoming: Path, sources: Path) -> None:
    """Touches only what changed, so cargo rebuilds only that. The clocks of the two machines
    differ, which is why the sent modification times are not used."""
    wanted = files_in(incoming)
    for path in files_in(sources) - wanted:
        (sources / path).unlink()
    for path in wanted:
        new, old = incoming / path, sources / path
        if not old.exists() or not filecmp.cmp(new, old, shallow=False):
            old.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(new, old)


def environment(root: Path) -> dict[str, str]:
    return os.environ | {
        "PATH": f"{root}/bin:{Path.home()}/.cargo/bin:{os.environ['PATH']}",
        "CARGO_TARGET_DIR": f"{root}/target",
        "CARGO_BUILD_TARGET": TARGET,
        "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER": "rust-lld",
        "CC_x86_64_pc_windows_msvc": "clang-cl",
        "GPUI_SHADERS_DIR": f"{root}/shaders",
        "LIB": f"{root}/winlibs/x64",
        # The .pdb files stay here, so making them would only take time.
        "CARGO_PROFILE_DEV_DEBUG": "false",
        "CARGO_PROFILE_DEV_STRIP": "debuginfo",
    }


def programs(messages: bytes, sources: Path, only_tests: bool) -> dict[Path, str]:
    """Programs and DLLs of the workspace, each with the folder of its crate."""
    found = {}
    for message in map(json.loads, messages.splitlines()):
        if message["reason"] != "compiler-artifact":
            continue
        crate = Path(message["manifest_path"]).parent
        if not crate.is_relative_to(sources) or only_tests != message["profile"]["test"]:
            continue
        for name in message["filenames"]:
            if name.endswith((".exe", ".dll")):
                found[Path(name)] = crate.relative_to(sources).as_posix()
    return found


def send(found: dict[Path, str], sources: Path, incoming: Path) -> None:
    index = incoming / "index.tsv"
    index.write_text("".join(f"{path.name}\t{crate}\n" for path, crate in found.items()))
    zstd = subprocess.Popen(["zstd", "-q", "-1", "-T0"], stdin=subprocess.PIPE)
    with tarfile.open(fileobj=zstd.stdin, mode="w|") as archive:
        for path in [index, sources / "Cargo.lock", *found]:
            archive.add(path, path.name)
    zstd.stdin.close()
    zstd.wait()


def main() -> int:
    root = Path.cwd()
    if shutil.disk_usage(root).free < LEAST_FREE_GB << 30:
        sys.exit(f"The build machine has less than {LEAST_FREE_GB} GB of disk space left.")
    incoming, copy, command = Path(sys.argv[1]), sys.argv[2], sys.argv[3:]
    sources = root / "copies" / copy
    sources.mkdir(parents=True, exist_ok=True)
    mirror(incoming, sources)

    makes_programs = command[0] in ("build", "test")
    messages = ["--message-format=json-render-diagnostics"] if makes_programs else []
    result = subprocess.run(
        ["nice", "-n", "5", "cargo", *command, *messages],
        cwd=sources,
        env=environment(root),
        stdout=subprocess.PIPE if makes_programs else sys.stderr,
    )
    is_done = result.returncode == 0 and makes_programs
    found = programs(result.stdout, sources, command[0] == "test") if is_done else {}
    send(found, sources, incoming)
    return result.returncode


sys.exit(main())
