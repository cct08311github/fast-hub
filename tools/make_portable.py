"""Packs the FastHub that needs no installing:
  make_portable.py <FastHub.exe> <where to>

Writes the archive, its fingerprint and the text of its download page. The page is also the release notes: its first
line says that nothing is released yet, or names the version of the program. The program must pass check_exe.py, with its
.pdb beside it. Check the version and the PDB before packing only the program and documents.
The same input and compression tools give the same bytes. A failed build cleans up its three outputs.
"""
import hashlib
import io
import pathlib
import sys
import tomllib
import zipfile

sys.dont_write_bytecode = True  # no __pycache__ in the source folder
import check_exe
from make_release import VERSION

ROOT = pathlib.Path(__file__).resolve().parent.parent
FOLDER = "FastHub/"


def version():
    manifest = ROOT / "crates" / "app" / "Cargo.toml"
    try:
        package = tomllib.loads(manifest.read_text(encoding="utf-8")).get("package")
    except (OSError, ValueError):
        sys.exit("not packed: unreadable application manifest")
    found = package.get("version") if isinstance(package, dict) else None
    if not isinstance(found, str) or not VERSION.fullmatch(found) or any(int(n) > 65535 for n in found.split(".")):
        sys.exit("not packed: missing or invalid application version")
    return found


def headed_for(text, release):
    """Whether the page may go with this version: not to be released yet, or headed by exactly this version."""
    title = text.split("\n", 1)[0].removesuffix("\r")
    return title in ("## 尚未發佈", f"## {release}") or title.startswith(f"## {release}\u3000")


def for_notepad(path):
    """The text with a byte order mark and the line ends of Windows, however it was checked out."""
    text = path.read_text(encoding="utf-8-sig")
    return ("\ufeff" + text.replace("\n", "\r\n")).encode("utf-8")


def checked(program, expected_version):
    """The bytes of the program, if it may be handed out."""
    if program.name != "FastHub.exe":
        sys.exit("not packed: the program must be named FastHub.exe")
    if not program.with_suffix(".pdb").is_file():
        sys.exit("not packed: FastHub.pdb is not beside the program")
    data = program.read_bytes()
    try:
        found = check_exe.problems(data, program.name, True, expected_version=expected_version,
                                   pdb=program.with_suffix(".pdb").read_bytes())
    except (Exception, SystemExit) as error:
        found = [f"could not be checked ({error!r})"]
    if found:
        sys.exit("not packed because of " + "; ".join(found))
    return data


def pack(files):
    packed = io.BytesIO()
    with zipfile.ZipFile(packed, "w") as archive:
        for name, content in files:
            # Keep file dates and host-specific attributes out of comparisons.
            info = zipfile.ZipInfo(FOLDER + name, (2020, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            info.create_system = 0
            archive.writestr(info, content, compresslevel=9)
    return packed.getvalue()


def main(arguments):
    if len(arguments) != 2:
        sys.exit(__doc__)
    program, to = map(pathlib.Path, arguments)
    release = version()
    name = f"FastHub-{release}-win-x64"
    to.mkdir(parents=True, exist_ok=True)
    archive, fingerprint, page = (to / (name + end) for end in (".zip", ".zip.sha256", ".md"))
    outputs = (archive, fingerprint, page)
    # Those of an earlier run would not belong to what comes now.
    for output in outputs:
        output.unlink(missing_ok=True)
    try:
        guide = for_notepad(ROOT / "tools" / "使用說明.txt")
        text = (ROOT / "tools" / "下載頁.md").read_text(encoding="utf-8-sig")
        if b"{zip}" not in guide or "{zip}" not in text or "{sha256}" not in text:
            sys.exit("not packed: missing download placeholder")
        if not headed_for(text, release):
            sys.exit(f"not packed: the download page is not headed '## 尚未發佈' or '## {release}'")
        guide = guide.replace(b"{zip}", archive.name.encode("ascii"))
        archive.write_bytes(pack([
            ("FastHub.exe", checked(program, release)),
            ("使用說明.txt", guide),
            ("LICENSE.txt", for_notepad(ROOT / "LICENSE")),
            ("THIRD-PARTY-LICENSES.txt", for_notepad(ROOT / "THIRD-PARTY-LICENSES.txt")),
        ]))
        # Of what is on the disk.
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        fingerprint.write_bytes(f"{digest}  {archive.name}\n".encode("ascii"))
        page.write_bytes(text.replace("{zip}", archive.name).replace("{sha256}", digest).encode("utf-8"))
    except BaseException:
        for output in outputs:
            output.unlink(missing_ok=True)
        raise
    print(f"{archive.name}  {digest}")


if __name__ == "__main__":
    main(sys.argv[1:])
