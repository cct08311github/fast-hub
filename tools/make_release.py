"""Packs a folder and signs it:  make_release.py <product> <version> <folder> <where to> -- <command that signs>

The command gets the bytes to sign on its standard input and gives the ECDSA signature (DER) on its standard output.
The private key stays wherever that command has it. The fingerprints are always taken from the files packed here, so
nothing is ever signed that was not seen. The format is described in crates/setup-core/src/release.rs.
"""
import hashlib
import json
import pathlib
import re
import subprocess
import sys
import zipfile

FIRST_LINE = b"fast-release-1\n"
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
            # A fixed date, so that the same files always give the same archive.
            info = zipfile.ZipInfo(file.relative_to(folder).as_posix(), (2020, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, file.read_bytes())


def describe(path):
    data = path.read_bytes()
    files = []
    with zipfile.ZipFile(path) as archive:
        for info in archive.infolist():
            # In front of the packed bytes: 30 fixed ones, the name, and a part whose length stands at 28.
            at = info.header_offset
            offset = at + 30 + int.from_bytes(data[at + 26:at + 28], "little") + int.from_bytes(data[at + 28:at + 30], "little")
            files.append({
                "path": info.filename, "size": info.file_size, "sha256": hashlib.sha256(archive.read(info)).hexdigest(),
                "offset": offset, "packed": info.compress_size,
            })
    return {"size": len(data), "sha256": hashlib.sha256(data).hexdigest()}, files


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
    split = sys.argv.index("--")
    product, version, folder, to = sys.argv[1:split]
    to = pathlib.Path(to)
    to.mkdir(parents=True, exist_ok=True)
    archive = to / f"{product}-{version}.zip"
    pack(pathlib.Path(folder), archive)
    about, files = describe(archive)
    check(product, version, about, files)
    text = json.dumps({"product": product, "version": version, "archive": about, "files": files}, separators=(",", ":")).encode()
    signature = subprocess.run(sys.argv[split + 1:], input=FIRST_LINE + text, stdout=subprocess.PIPE, check=True).stdout
    (to / f"{product}-{version}.fastsig").write_bytes(FIRST_LINE + plain(signature).hex().encode() + b"\n" + text)
    print(f"{archive.name}  {about['sha256']}")


main()
