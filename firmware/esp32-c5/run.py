#!/usr/bin/env python3
"""Sets up, builds and boots the firmware for the ESP32-C5, in Espressif's emulator.

    firmware/esp32-c5/run.py [--board NAME] [setup] [build] [boot]

With no word it does all three. Each can be named by itself:

    setup   gets ESP-IDF, its compiler, its Python packages, the emulator and, for one of
            the trials, workerd, in the versions of `versions.toml` and `python.txt`, and looks at the hashes of
            all but the Python packages. Over 4 GB, in the folder `SOLARPDS_ESP`
            names or `.espressif` here. Also has cargo get the crates. What is there
            already is left, and if this was cut off, the next one gets the rest. This
            is the only step that uses the internet.
    build   makes `build/firmware.bin`, all that goes into the chip's flash, and says how
            large the parts are.
    boot    makes an empty card, starts the firmware in the emulator and waits until it
            says that it is done. The firmware looks at its files, threads and Wi-Fi.

The board is `t-dongle`, LilyGO's T-Dongle-C5, or `xiao`, Seeed's XIAO ESP32-C5. They differ
in the pins that the card is on, and only the first has a screen, an LED and a button that the
firmware uses. The emulator looks at the one that selects the card and at
no other, so whether the rest are right only a board can say.

The emulator is run in a network of its own, in which there is only this program: nothing
that the firmware does can reach the internet. Needs Linux, Python 3.11, git, cmake, ninja,
rustup, a C compiler, and mkfs.fat and mcopy (Debian's dosfstools and mtools).
"""

import argparse
import contextlib
import ctypes
import fcntl
import hashlib
import importlib.util
import json
import os
import platform
import re
import shutil
import socket
import struct
import subprocess
import sys
import tarfile
import tomllib
import urllib.request

# Debian has mkfs.fat and fsck.fat where only root looks.
os.environ["PATH"] = os.environ.get("PATH", os.defpath) + ":/usr/sbin:/sbin"

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
TOOLS = os.path.abspath(os.environ.get("SOLARPDS_ESP", os.path.join(HERE, ".espressif")))
BUILD = os.path.join(HERE, "build")
FIRMWARE = os.path.join(BUILD, "firmware.bin")
CHIP = "esp32c5"
TARGET = "riscv32imac-esp-espidf"
FLASH = 8 * 1024 * 1024
APP_ROOM = 0x7F0000  # as in partitions.csv

IDF = os.path.join(TOOLS, "esp-idf")
VENV = os.path.join(TOOLS, "venv")
EMULATOR = os.path.join(TOOLS, "emulator", "esp-emu")
WORKERD = os.path.join(TOOLS, "workerd", "workerd")

# The boards: what each is called in `main/Kconfig.projbuild`, and the pin that selects its card.
BOARDS = {"t-dongle": ("T_DONGLE", 23), "xiao": ("XIAO", 25)}

# On a card that is made here: how long the file with the settings is, and how many MiB of
# what is free hold noise.
SETTINGS, NOISE = 4096, 64

# The network that the emulator offers the firmware.
SSID, PASSWORD = "myssid", "mypassword"

# What the chip says when it falls over, and as what else starts it again after that. It says
# `rst:` once at each start.
FELL = re.compile(r"Guru Meditation|panicked at|abort\(\)|assert failed|stack overflow|^rst:.*", re.M)


def fell(said):
    """The lines that show that the firmware fell over, but not its first start."""
    found = FELL.findall(said)
    return found[1:] if found and found[0].startswith("rst:") else found


def versions():
    with open(os.path.join(HERE, "versions.toml"), "rb") as file:
        return tomllib.load(file)


def rust():
    with open(os.path.join(ROOT, "rust-toolchain.toml"), "rb") as file:
        return tomllib.load(file)["toolchain"]["channel"]


def run(command, **more):
    """Runs a command, and stops here if it fails."""
    done = subprocess.run(command, **more)
    if done.returncode != 0:
        sys.exit(f"failed ({done.returncode}): {' '.join(map(str, command))}")
    return done


def environment():
    """What ESP-IDF's tools look for, which its `export.sh` would set."""
    env = {name: value for name, value in os.environ.items() if not name.startswith("IDF_")}
    env.update(
        IDF_PATH=IDF,
        IDF_TOOLS_PATH=os.path.join(TOOLS, "tools"),
        IDF_PYTHON_ENV_PATH=VENV,
        ESP_IDF_VERSION=versions()["esp-idf"]["tag"].removeprefix("v"),
        # Its registry of components and list of allowed packages are on the internet.
        IDF_COMPONENT_MANAGER="0",
        IDF_PYTHON_CHECK_CONSTRAINTS="no",
    )
    paths = [os.path.join(VENV, "bin")]
    with open(os.path.join(IDF, "tools", "tools.json")) as file:
        known = {tool["name"]: tool for tool in json.load(file)["tools"]}
    for name in versions()["esp-idf"]["tools"]:
        version = next(v["name"] for v in known[name]["versions"] if v["status"] == "recommended")
        folder = os.path.join(TOOLS, "tools", "tools", name, version)
        if not os.path.isdir(folder):
            sys.exit(f"{name} {version} is not there: run `run.py setup`")
        paths += [os.path.join(folder, *path) for path in known[name]["export_paths"]]
        for variable, value in known[name]["export_vars"].items():
            env[variable] = value.replace("${TOOL_PATH}", folder)
    env["PATH"] = ":".join(paths + [env["PATH"]])
    return env


def setup():
    wanted = versions()
    # What would otherwise be missed only after the download.
    if platform.system() != "Linux" or platform.machine() not in wanted["emulator"]["files"]:
        sys.exit(f"this needs Linux, on one of {', '.join(wanted['emulator']['files'])}")
    needed = {"git": "git", "cmake": "cmake", "ninja": "ninja-build", "cc": "gcc",
              "mkfs.fat": "dosfstools", "mcopy": "mtools"}
    lacks = [package for program, package in needed.items() if not shutil.which(program)]
    lacks += [] if importlib.util.find_spec("ensurepip") else ["python3-venv"]
    if lacks:
        sys.exit(f"first, on Debian or Ubuntu: sudo apt install {' '.join(lacks)}")
    if not shutil.which("rustup"):
        sys.exit("rustup is not there: https://rustup.rs says how to get it")
    os.makedirs(TOOLS, exist_ok=True)
    idf = wanted["esp-idf"]
    if not os.path.isdir(IDF):
        # It has its name only once all of it is there, since git cannot go on with one that was
        # cut off.
        part = IDF + ".part"
        shutil.rmtree(part, ignore_errors=True)
        run(["git", "clone", "--depth", "1", "--branch", idf["tag"], idf["url"], part])
        run(["git", "-C", part, "submodule", "update", "--init", "--recursive", "--depth", "1"])
        os.rename(part, IDF)
    commit = run(["git", "-C", IDF, "rev-parse", "HEAD"], stdout=subprocess.PIPE, text=True)
    if commit.stdout.strip() != idf["commit"]:
        sys.exit(f"{IDF} is at {commit.stdout.strip()} and not at {idf['commit']}")

    python = os.path.join(VENV, "bin", "python")
    if not os.path.exists(python) or subprocess.run([python, "-m", "pip", "--version"],
                                                    stdout=subprocess.DEVNULL).returncode != 0:
        run([sys.executable, "-m", "venv", "--clear", VENV])
    run([python, "-m", "pip", "install", "--quiet", "--no-deps", "-r",
         os.path.join(HERE, "python.txt")])
    env = {**os.environ, "IDF_PATH": IDF, "IDF_TOOLS_PATH": os.path.join(TOOLS, "tools")}
    run([python, os.path.join(IDF, "tools", "idf_tools.py"), "--non-interactive", "install",
         f"--targets={CHIP}", *idf["tools"]], env=env)
    get(EMULATOR, wanted["emulator"])
    get(WORKERD, wanted["workerd"])
    run(["rustup", "toolchain", "install", rust(), "--profile", "minimal", "--component", "rust-src"])
    # As in `build`: without this it leaves out what the standard library is made with.
    run(["cargo", f"+{rust()}", "fetch", "--locked"], cwd=os.path.join(HERE, "app"),
        env={**os.environ, "RUSTC_BOOTSTRAP": "1"})


def get(program, wanted):
    """Gets a program that is one file of an archive, unless it is there."""
    if os.path.exists(program):
        said = run([program, "--version"], stdout=subprocess.PIPE, text=True).stdout
        if wanted["version"] not in said.split():
            sys.exit(f"{program} is not {wanted['version']}, but: {said}")
        return
    machine = platform.machine()
    if machine not in wanted["files"]:
        sys.exit(f"versions.toml names none for {machine}: {program}")
    name, sha256 = wanted["files"][machine]
    folder, itself = os.path.split(program)
    os.makedirs(folder, exist_ok=True)
    archive = os.path.join(folder, os.path.basename(name))
    with urllib.request.urlopen(f"{wanted['url']}/{name}") as answer, open(archive, "wb") as file:
        shutil.copyfileobj(answer, file)
    with open(archive, "rb") as file:
        found = hashlib.file_digest(file, "sha256").hexdigest()
    if found != sha256:
        os.remove(archive)
        sys.exit(f"{name} has the hash {found} and not {sha256}")
    # It gets its name once all of it is there, for whoever is stopped here.
    with tarfile.open(archive) as files:
        inside = [one for one in files if one.isfile() and one.name.endswith(f"/{itself}")]
        inside[0].name = itself + ".part"
        files.extract(inside[0], folder, filter="data")
    os.replace(program + ".part", program)
    os.remove(archive)


def an_authority_more():
    """Copies the crate with the authorities that Rust's side trusts, puts the one of the
    repository's own tests beside them, and returns what tells cargo to take the copy.

    What is built with it is never for a board: the key of a server that it trusts is in the
    repository for all to read."""
    app, tls = os.path.join(HERE, "app"), os.path.join(ROOT, "crates", "fetch", "tests", "tls")
    known = json.loads(run(["cargo", f"+{rust()}", "metadata", "--format-version", "1", "--locked"],
                           cwd=app, stdout=subprocess.PIPE).stdout)
    crate = next(one for one in known["packages"] if one["name"] == "webpki-roots")
    copy = os.path.join(BUILD, "webpki-roots")
    shutil.rmtree(copy, ignore_errors=True)
    shutil.copytree(os.path.dirname(crate["manifest_path"]), copy)

    def part(at):
        """Where in the certificate the part that begins here has its content, and its end."""
        size, at = der[at + 1], at + 2
        if size > 127:
            size, at = int.from_bytes(der[at:at + size - 128]), at + size - 128
        return at, at + size

    with open(os.path.join(tls, "authority.der"), "rb") as file:
        der = file.read()
    # A certificate, and in it: version, number, algorithm, issuer, dates, subject, key.
    parts = [part(part(part(0)[0])[0])]
    while len(parts) < 7:
        parts.append(part(parts[-1][1]))
    subject, key = (", ".join(map(str, der[slice(*parts[n])])) for n in (5, 6))
    source = os.path.join(copy, "src", "lib.rs")
    with open(source) as file:
        text = file.read()
    begins = "pub const TLS_SERVER_ROOTS: &[TrustAnchor<'static>] = &["
    if text.count(begins) != 1:
        sys.exit("webpki-roots is not written as it was")
    with open(source, "w") as file:
        file.write(text.replace(begins, f"""{begins}
    TrustAnchor {{
        subject: Der::from_slice(&[{subject}]),
        subject_public_key_info: Der::from_slice(&[{key}]),
        name_constraints: None,
    }},"""))
    return ["--config", f"patch.crates-io.webpki-roots.path='{copy}'"]


@contextlib.contextmanager
def for_tests():
    """What is built or started within this is the firmware that trusts the authority of the
    tests as well. It has a folder of its own."""
    global BUILD, FIRMWARE
    before = BUILD, FIRMWARE
    BUILD = os.path.join(HERE, "build", "tests-only")
    FIRMWARE = os.path.join(BUILD, "firmware.bin")
    os.makedirs(BUILD, exist_ok=True)
    try:
        yield
    finally:
        BUILD, FIRMWARE = before


def build(board, more=()):
    """`more` is for cargo."""
    env = environment()
    # If this fails, nothing may be left that could be taken for its outcome.
    if os.path.exists(FIRMWARE):
        os.remove(FIRMWARE)
    # What only the chip's build of the C in Rust's crates is told. ring asks for `__ILP32__`
    # to know the size of a pointer, and this compiler does not say it of itself. SQLite is
    # told that there is `pread`, which it only believes of systems it knows, and to map
    # nothing; and that a write that is cut off can spoil the rest of its sector, so that it
    # ends each commit on a sector of its own. The crates ask for code that could be moved,
    # which only makes it larger.
    # The first is ESP-IDF's own: without it the compiler takes the headers of another C
    # library than the one that is linked, where `O_CREAT` is another number.
    cc = {
        f"CC_{TARGET.replace('-', '_')}": "riscv32-esp-elf-gcc",
        f"AR_{TARGET.replace('-', '_')}": "riscv32-esp-elf-ar",
        f"CFLAGS_{TARGET.replace('-', '_')}":
            "-specs=picolibc.specs -D__PICOLIBC_ERRNO_FUNCTION=__errno"
            " -march=rv32imac_zicsr_zifencei -mabi=ilp32 -ffunction-sections -fdata-sections"
            f" -fno-pic -I{os.path.join(HERE, 'app', 'include')} -D__ILP32__=1"
            " -DHAVE_PREAD=1 -DHAVE_PWRITE=1 -DSQLITE_MAX_MMAP_SIZE=0"
            " -DSQLITE_POWERSAFE_OVERWRITE=0",
        # The standard library is made from source, which is not a thing of stable Rust.
        "RUSTC_BOOTSTRAP": "1",
    }
    app = os.path.join(HERE, "app")
    # What is taken from elsewhere changes the lock file, which is put back.
    lock = os.path.join(app, "Cargo.lock")
    with open(lock, "rb") as file:
        locked = file.read()
    try:
        run(["cargo", f"+{rust()}", "build", "--release", *(more or ["--locked"])], cwd=app,
            env={**env, **cc})
    finally:
        with open(lock, "wb") as file:
            file.write(locked)
    os.makedirs(BUILD, exist_ok=True)
    library = os.path.join(BUILD, "libsolarpds_app.a")
    shutil.copy2(os.path.join(app, "target", TARGET, "release", "libsolarpds_app.a"), library)

    # The full settings are made again whenever the few that are ours have changed.
    full, ours = os.path.join(BUILD, "sdkconfig"), os.path.join(BUILD, "sdkconfig.ours")
    with open(os.path.join(HERE, "sdkconfig.defaults")) as file:
        wanted = file.read() + f"CONFIG_SOLARPDS_BOARD_{BOARDS[board][0]}=y\n"
    if os.path.exists(full) and built_with() != wanted:
        os.remove(full)
    with open(ours, "w") as file:
        file.write(wanted)
    done = subprocess.run(
        [os.path.join(VENV, "bin", "python"), os.path.join(IDF, "tools", "idf.py"),
         "-C", HERE, "-B", BUILD, f"-DIDF_TARGET={CHIP}", f"-DSDKCONFIG={full}",
         f"-DSDKCONFIG_DEFAULTS={ours}",
         f"-DSOLARPDS_APP={library}", "build"],
        env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
    )
    with open(os.path.join(BUILD, "build.log"), "w") as file:
        file.write(done.stdout)
    if done.returncode != 0:
        wrong = [line for line in done.stdout.splitlines()
                 if len(line) < 400 and ("error" in line or "undefined" in line)]
        sys.exit("\n".join(wrong[:40] or done.stdout.splitlines()[-40:]) + "\nESP-IDF's build failed")
    run([os.path.join(VENV, "bin", "python"), "-m", "esptool", "--chip", CHIP, "merge-bin",
         "--output", FIRMWARE, "--pad-to-size", "8MB", "@flash_args"],
        cwd=BUILD, env=env, stdout=subprocess.DEVNULL)
    app = os.path.getsize(os.path.join(BUILD, "solarpds.bin"))
    print(f"program: {app} bytes, {100 * app / APP_ROOM:.0f}% of the {APP_ROOM} there is room for")


def built_with():
    """The settings of ours that the last build had, or none."""
    try:
        with open(os.path.join(BUILD, "sdkconfig.ours")) as file:
            return file.read()
    except FileNotFoundError:
        return ""


def built_for():
    """The board that the last build was for."""
    return next(board for board, (name, _) in BOARDS.items() if f"_BOARD_{name}=y" in built_with())


def make_card(path, settings, files=(), megabytes=4096, cluster=64):
    """Makes a card's image: one FAT32 volume with `solarpds.txt` on it, and `files`, pairs
    of a file here and its name there. It is a card of 4 GB with clusters of 32 KiB, as they
    are sold, and takes up only what is written on it. What is free on it is not empty, but
    holds noise, as on a card that has been in use. For a trial it can be smaller, with fewer
    sectors in a cluster."""
    if os.path.exists(path):
        os.remove(path)
    with open(path, "wb") as file:
        file.truncate(megabytes << 20)
    run(["mkfs.fat", "-F", "32", "-s", str(cluster), path], stdout=subprocess.DEVNULL)
    with open(path, "r+b") as file:
        file.seek(place_of(file, 3))
        for _ in range(NOISE):
            file.write(os.urandom(1 << 20))
    run(["mcopy", "-i", path, "-", "::solarpds.txt"], input=b"\n" * SETTINGS)
    tell(path, settings)
    for here, there in files:
        run(["mcopy", "-i", path, here, f"::{there}"])


def place_of(card, cluster):
    """Where on a card without a partition table this cluster is, in bytes."""
    card.seek(0)
    first = card.read(512)
    sectors, reserved, tables = first[13], int.from_bytes(first[14:16], "little"), first[16]
    size = int.from_bytes(first[36:40], "little")
    return 512 * (reserved + tables * size + (cluster - 2) * sectors)


def tell(card, settings):
    """Writes the settings on a card, in place of those there. Nothing else on it changes, not
    even the file's entry in its folder: if the card was cut off, the next start has that to
    put right."""
    text = "".join(f"{name} = {value}\n" for name, value in settings.items()).encode()
    if len(text) > SETTINGS:
        sys.exit("these settings are too long")
    where = run(["mshowfat", "-i", card, "::solarpds.txt"], stdout=subprocess.PIPE, text=True)
    with open(card, "r+b") as file:
        file.seek(place_of(file, int(re.search(r"<(\d+)", where.stdout)[1])))
        file.write(text.ljust(SETTINGS, b"\n"))


def shut_in():
    """Moves this process and all it starts into a network of its own, with nothing in it
    but itself."""
    CLONE_NEWUSER, CLONE_NEWNET = 0x10000000, 0x40000000
    libc = ctypes.CDLL(None, use_errno=True)
    uid, gid = os.getuid(), os.getgid()
    if libc.unshare(CLONE_NEWNET | (CLONE_NEWUSER if uid else 0)) != 0:
        sys.exit("no network of its own can be made for the emulator, so it is not started: "
                 + os.strerror(ctypes.get_errno()))
    if uid:
        for name, text in (("setgroups", "deny"), ("uid_map", f"0 {uid} 1"), ("gid_map", f"0 {gid} 1")):
            with open(f"/proc/self/{name}", "w") as file:
                file.write(text)
    SIOCSIFFLAGS, IFF_UP = 0x8914, 1
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as any_socket:
        fcntl.ioctl(any_socket, SIOCSIFFLAGS, struct.pack("16sH14x", b"lo", IFF_UP))


def emulator(card, *more, net="user"):
    """The command that starts the firmware with this card in."""
    if not os.path.exists(EMULATOR):
        sys.exit("the emulator is not there: run `run.py setup`, or set SOLARPDS_ESP")
    if not os.path.exists(FIRMWARE):
        sys.exit("there is no firmware yet: run `run.py build`")
    pin = BOARDS[built_for()][1]
    return [EMULATOR, "--chip", CHIP, "--firmware", FIRMWARE, "--psram-size", "8M",
            "--net", net, "--wifi-ssid", SSID, "--wifi-password", PASSWORD,
            "--sd", f"{card},cs={pin}", *more]


def boot(board):
    card = os.path.join(BUILD, "card.img")
    os.makedirs(BUILD, exist_ok=True)
    make_card(card, {"job": "look", "ssid": SSID, "password": PASSWORD})
    command = emulator(card, "--timeout", "120s", "--exit-on", "DONE: ")
    if board and board != built_for():
        sys.exit(f"the firmware there is for {built_for()}: build it for {board} first")
    shut_in()
    done = subprocess.run(
        command,
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace",
    )
    print(done.stdout)
    if "DONE: well" not in done.stdout or fell(done.stdout):
        sys.exit("the firmware did not get to its end")


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("steps", nargs="*", metavar="step")
    parser.add_argument("--board", choices=BOARDS, help="t-dongle if none is named")
    given = parser.parse_args()
    steps = given.steps or ["setup", "build", "boot"]
    known = {"setup": setup, "build": lambda: build(given.board or "t-dongle"),
             "boot": lambda: boot(given.board)}
    for step in steps:
        if step not in known:
            parser.error(f"there is no step `{step}`")
    for step in steps:
        known[step]()


if __name__ == "__main__":
    main()
