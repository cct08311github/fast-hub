"""Packs a folder and signs it:
  make_release.py [--test] <product> <version> <folder> <where to> -- <command that signs>

The command gets the bytes to sign on its standard input and gives the ECDSA signature (DER) on its standard output.
The private key stays wherever that command has it. The fingerprints are always taken from the files packed here, so
nothing is ever signed that was not seen. The format is described in crates/setup-core/src/release.rs.

Files with symbols (.pdb) are left out. The programs and libraries of FastSetup and FastHub must pass check_exe.py,
with their .pdb beside them in the folder; the other products are checked where they are built. Nothing that takes
releases signed with a test key is signed. --test leaves out these checks, for releases that only tests use; a release
that is published must never be made with it.
"""
import hashlib
import io
import json
import pathlib
import re
import subprocess
import sys
import zipfile

sys.dont_write_bytecode = True  # no __pycache__ in the source folder
import check_exe

FIRST_LINE = b"fast-release-1\n"
CHECKED_HERE = {"FastSetup", "FastHub"}
# The same rules as in crates/setup-core/src/release.rs, so that nothing is signed that would be refused.
PRODUCTS = {"FastSetup", "FastHub", "FastPdf", "FastEdit", "FastFiles", "FastRemote", "FastNotes", "FastVault"}
VERSION = re.compile(r"(0|[1-9][0-9]{0,5})(\.(0|[1-9][0-9]{0,5})){2}")
PART = re.compile(r"(?!(CON|PRN|AUX|NUL|COM.|LPT.)(\.|$))[A-Za-z0-9_-]([A-Za-z0-9._-]*[A-Za-z0-9_-])?", re.IGNORECASE)


def check(product, version, archive, files):
    names = [file["path"] for file in files]
    problems = [f"the name {n!r}" for n in names if len(n) > 200 or not all(PART.fullmatch(p) for p in n.split("/"))]
    rules = {
        "the product": product in PRODUCTS,
        "the version": VERSION.fullmatch(version),
        "the number of files": 1 <= len(names) <= 5_000 and (product != "FastSetup" or names == ["FastSetup.exe"]),
        "names that differ only in upper and lower case": len({n.lower() for n in names}) == len(names),
        "the size": archive["size"] <= 1 << 30 and sum(file["size"] for file in files) <= 4 << 30,
    }
    problems += [rule for rule, is_kept in rules.items() if not is_kept]
    if problems:
        sys.exit("not signed because of " + ", ".join(problems))


def pack(folder, path):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for file in sorted(p for p in folder.rglob("*") if p.is_file()):
            if file.suffix.lower() == ".pdb":
                print("left out:", file.relative_to(folder).as_posix())
                continue
            # A fixed date, so that the same files always give the same archive.
            info = zipfile.ZipInfo(file.relative_to(folder).as_posix(), (2020, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, file.read_bytes())


def describe(data):
    files = []
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        for info in archive.infolist():
            # In front of the packed bytes: 30 fixed ones, the name, and a part whose length stands at 28.
            at = info.header_offset
            offset = at + 30 + int.from_bytes(data[at + 26:at + 28], "little") + int.from_bytes(data[at + 28:at + 30], "little")
            files.append({
                "path": info.filename, "size": info.file_size, "sha256": hashlib.sha256(archive.read(info)).hexdigest(),
                "offset": offset, "packed": info.compress_size,
            })
    return {"size": len(data), "sha256": hashlib.sha256(data).hexdigest()}, files


def unfit(product, folder, packed):
    """Why the packed files must not be released. Looks at the bytes in the archive, which are what is signed."""
    reasons = []
    with zipfile.ZipFile(io.BytesIO(packed)) as archive:
        for info in archive.infolist():
            name, data = info.filename, archive.read(info)
            if b"FASTSETUP-TEST-KEY" in data:
                reasons.append(f"{name}: takes releases signed with a test key")
            if product not in CHECKED_HERE or not name.lower().endswith((".exe", ".dll")):
                continue
            has_symbols = (folder / name).with_suffix(".pdb").is_file()
            try:
                found = check_exe.problems(data, pathlib.PurePosixPath(name).name, has_symbols)
            except (Exception, SystemExit) as error:
                found = [f"could not be checked ({error!r})"]
            reasons += [f"{name}: {problem}" for problem in found]
    return reasons


def plain(der):
    """r and s, 32 bytes each, out of SEQUENCE { INTEGER r, INTEGER s }."""
    assert der[0] == 0x30 and der[1] == len(der) - 2, "not an ECDSA P-256 signature"
    numbers, rest = b"", der[2:]
    while rest:
        assert rest[0] == 2
        numbers += int.from_bytes(rest[2:2 + rest[1]], "big").to_bytes(32, "big")
        rest = rest[2 + rest[1]:]
    assert len(numbers) == 64
    return numbers


def main():
    arguments = sys.argv[1:]
    is_test = arguments[:1] == ["--test"]
    if is_test:
        del arguments[0]
    split = arguments.index("--")
    product, version, folder, to = arguments[:split]
    folder, to = pathlib.Path(folder), pathlib.Path(to)
    to.mkdir(parents=True, exist_ok=True)
    archive = to / f"{product}-{version}.zip"
    signed = to / f"{product}-{version}.fastsig"
    # One from an earlier run would not fit the new archive.
    signed.unlink(missing_ok=True)
    try:
        pack(folder, archive)
        # Read once, so that what is described, checked and signed is the same bytes.
        data = archive.read_bytes()
        about, files = describe(data)
        check(product, version, about, files)
        if is_test:
            print("TEST RELEASE: the programs were not checked", file=sys.stderr)
        elif reasons := unfit(product, folder, data):
            sys.exit("not signed because of " + "; ".join(reasons))
        release = {"product": product, "version": version, "archive": about, "files": files}
        text = json.dumps(release, separators=(",", ":")).encode()
        command = arguments[split + 1:]
        signature = subprocess.run(command, input=FIRST_LINE + text, stdout=subprocess.PIPE, check=True).stdout
        signed.write_bytes(FIRST_LINE + plain(signature).hex().encode() + b"\n" + text)
    except BaseException:
        # An archive without its signature is no release, and must not be taken for one.
        archive.unlink(missing_ok=True)
        signed.unlink(missing_ok=True)
        raise
    print(f"{archive.name}  {about['sha256']}")


if __name__ == "__main__":
    main()
