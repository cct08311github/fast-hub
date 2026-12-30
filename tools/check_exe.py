"""Fails unless the program is hardened, links only known Windows libraries, and has no network ones."""
import hashlib, pathlib, struct, sys

def pdb_id(data: bytes) -> bytes:
    """Read GUID and Age from stream 1 of an MSF 7 PDB, in CodeView order."""
    # Require the original linker output. A subsequently rewritten PDB with a new info-stream age is not accepted.
    if not data.startswith(b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0"):
        raise ValueError("invalid PDB format")
    block, _, blocks, length, _, page = struct.unpack_from("<6I", data, 32)
    if block not in (512, 1024, 2048, 4096, 8192, 16384, 32768, 65536) or blocks * block != len(data):
        raise ValueError("invalid PDB block size")

    def pages(size):
        return (size + block - 1) // block

    def at(number):
        if not 0 < number < blocks:
            raise ValueError("invalid PDB page")
        return number * block

    # The block map lists the pages of the stream directory. The first two stream lengths
    # tell us where the block list for stream 1 begins. We need only the first 28 bytes.
    count = pages(length)
    if not count or count > min(blocks, block // 4):
        raise ValueError("invalid PDB directory size")
    indices = struct.unpack_from(f"<{count}I", data, at(page))
    if len(set(indices)) != count:
        raise ValueError("duplicate PDB directory page")
    directory = b"".join(data[at(i):at(i) + block] for i in indices)[:length]
    streams, old, info = struct.unpack_from("<III", directory)
    if streams < 2 or not 28 <= info <= len(data):
        raise ValueError("missing PDB information stream")
    offset = 4 + streams * 4 + (0 if old == 0xffffffff else pages(old) * 4)
    if offset + pages(info) * 4 > len(directory):
        raise ValueError("incomplete PDB stream directory")
    first, = struct.unpack_from("<I", directory, offset)
    age, guid = struct.unpack_from("<4s16s", data, at(first) + 8)
    return guid + age


def version_words(resources, base):
    """The file and product version in every language of RT_VERSION, id 1."""
    def read(fmt, offset):
        return struct.unpack_from("<" + fmt, resources, offset)

    def entries(offset):
        named, numbered = read("HH", offset + 12)
        return [read("II", offset + 16 + 8 * i) for i in range(named + numbered)]

    def subdirectory(offset, wanted):
        matches = [target for key, target in entries(offset) if key == wanted]
        if len(matches) != 1 or not matches[0] & 0x80000000:
            raise ValueError("missing or ambiguous version resource")
        return matches[0] & 0x7fffffff

    versions = []
    for _, target in entries(subdirectory(subdirectory(0, 16), 1)):
        if target & 0x80000000:
            raise ValueError("unexpected version directory")
        address, size = read("II", target)
        start = address - base
        if start < 0 or size < 92 or start + size > len(resources):
            raise ValueError("invalid version location")
        length, fixed, kind = read("HHH", start)
        key = "VS_VERSION_INFO\0".encode("utf-16le")
        if not 92 <= length <= size or fixed != 52 or kind != 0 or resources[start + 6:start + 38] != key:
            raise ValueError("invalid version header")
        # VS_FIXEDFILEINFO starts at the next DWORD boundary after the UTF-16 key.
        signature, revision, *words = read("6I", start + 40)
        if signature != 0xfeef04bd or revision != 0x10000:
            raise ValueError("invalid fixed file information")
        versions.append(words)
    return versions


def problems(data: bytes, name: str, has_symbols: bool, *, expected_version=None, pdb=None) -> list[str]:
    """What is wrong with the program or library `data` of the file `name`; `has_symbols` says whether its .pdb lies
    beside it. Prints what it looked at. What cannot be read as a 64-bit program raises an error."""
    ALLOWED = {
        "kernel32.dll", "advapi32.dll", "bcrypt.dll", "bcryptprimitives.dll", "ntdll.dll", "ole32.dll", "combase.dll", "shell32.dll",
    }
    # FastSetup has a window in the part with the rights of the user. The part with administrator rights is the same
    # program, so it links the same libraries; that it shows nothing is up to its code (raised.rs).
    if name == "FastSetup.exe":
        ALLOWED |= {"user32.dll", "gdi32.dll", "comctl32.dll", "uxtheme.dll", "dwmapi.dll", "oleaut32.dll"}
    if name == "FastHub.exe":
        ALLOWED |= {
            "user32.dll", "gdi32.dll", "d2d1.dll", "dwrite.dll", "dwmapi.dll", "wtsapi32.dll", "version.dll", "crypt32.dll",
            "imm32.dll", "oleaut32.dll", "rpcrt4.dll",
        }
    b = data
    u16 = lambda o: struct.unpack_from("<H", b, o)[0]
    u32 = lambda o: struct.unpack_from("<I", b, o)[0]
    pe = u32(0x3C)
    opt = pe + 24
    if (not b.startswith(b"MZ") or b[pe:pe + 6] != b"PE\0\0\x64\x86" or u16(opt) != 0x20b
            or u16(pe + 20) < 112 + 14 * 8 or u32(opt + 108) < 14):
        raise ValueError("not a 64-bit x86 program")
    sections = [struct.unpack_from("<8sIIII", b, opt + u16(pe + 20) + 40 * i) for i in range(u16(pe + 6))]


    def at(rva, length=1):
        for _, _, va, size, raw in sections:
            offset = rva - va
            if 0 <= offset < size and offset + length <= size and raw + offset + length <= len(b):
                return raw + offset
        raise ValueError("address outside file-backed section")


    def imports(directory, size, name):
        rva = u32(opt + 112 + 8 * directory)
        o = at(rva) if rva else None
        while o and u32(o + name):
            s = at(u32(o + name))
            yield b[s:b.index(b"\0", s)].decode().lower()
            o += size


    def debug_entries():
        rva, size = struct.unpack_from("<II", b, opt + 112 + 8 * 6)
        if not rva or not size or size % 28:
            raise ValueError("invalid debug directory")
        start = at(rva, size)
        for entry in range(start, start + size, 28):
            kind, length, address, raw = struct.unpack_from("<4I", b, entry + 12)
            if kind in (2, 20):
                if at(address, length) != raw or not length:
                    raise ValueError("invalid debug entry")
                yield kind, b[raw:raw + length]


    bad = []
    flags = u16(opt + 70)
    for bit, what in [(0x20, "64-bit ASLR"), (0x40, "ASLR"), (0x100, "DEP"), (0x4000, "Control Flow Guard")]:
        ok = bool(flags & bit)
        print("ok     " if ok else "MISSING", what)
        bad += [] if ok else [what]
    # Load configuration: where linked libraries may come from (0x800 = Windows system folder only).
    load = u32(opt + 112 + 8 * 10)
    depends = u16(at(load) + 0x4E) if load else 0
    print("ok     " if depends == 0x800 else "MISSING", "system-folder-only libraries")
    bad += [] if depends == 0x800 else ["DependentLoadFlags"]
    if b"FASTSETUP-TEST-KEY" in b:
        bad.append("takes releases signed with a test key")
    # The name of the file with the symbols, without the folder that it was built in.
    debug = list(debug_entries())
    records = [record for kind, record in debug if kind == 2]
    if any(len(record) < 25 or not record.startswith(b"RSDS") or b"\0" not in record[24:] for record in records):
        raise ValueError("invalid CodeView record")
    symbols = [record[24:record.index(b"\0", 24)].decode("utf-8", "replace") for record in records]
    print("symbols:", ", ".join(symbols))
    # The file itself lies beside the program, and is kept with it.
    if symbols != [pathlib.PurePath(name).with_suffix(".pdb").name] or not has_symbols:
        bad.append("not just its own symbols")
    if name == "FastHub.exe":
        extended = [record for kind, record in debug if kind == 20]
        if len(extended) != 1 or len(extended[0]) < 2 or not (extended[0][0] & 1):
            bad.append("CET compatibility")
    if expected_version is not None:
        # A fourth part that is not given is 0, as in the resource of FastSetup.
        major, minor, patch, build = [*map(int, expected_version.split(".")), 0][:4]
        wanted = [(major << 16) | minor, (patch << 16) | build] * 2
        address, size = struct.unpack_from("<II", b, opt + 112 + 8 * 2)
        start = at(address, size)
        versions = version_words(b[start:start + size], address)
        if not versions or any(version != wanted for version in versions):
            bad.append("file or product version differs from " + expected_version)
        if pdb is None or len(records) != 1 or records[0][4:24] != pdb_id(pdb):
            bad.append("PDB does not match this build")
    # Import descriptors, and delay load descriptors: size of one entry, offset of the name.
    static = set(imports(1, 20, 12))
    delayed = set(imports(13, 32, 4))
    print("static import table:", ", ".join(sorted(static)))
    print("delay import table:", ", ".join(sorted(delayed)))
    found = sorted(static | delayed)
    bad += [n for n in found if n not in ALLOWED and not n.startswith("api-ms-win-")]
    bad += [n for n in found if n.startswith("api-ms-win-") and not n.startswith(("api-ms-win-core-", "api-ms-win-crt-"))]
    for w in ("ws2_32.dll", "winhttp.dll", "wininet.dll", "urlmon.dll"):
        if w in b.lower().decode("latin1") or w.encode("utf-16le") in b.lower():
            bad.append("mentions " + w)
    print("size", len(b), "sha256", hashlib.sha256(b).hexdigest())
    return bad


if __name__ == "__main__":
    path = pathlib.Path(sys.argv[1])
    bad = problems(path.read_bytes(), path.name, path.with_suffix(".pdb").is_file())
    if bad:
        sys.exit("problems: " + ", ".join(bad))
