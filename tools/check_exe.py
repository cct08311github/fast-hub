"""Fails unless the program is hardened, links only known Windows libraries, and has no network ones."""
import hashlib, pathlib, struct, sys

def problems(data: bytes, name: str, has_symbols: bool) -> list[str]:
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
    assert b[pe:pe + 4] == b"PE\0\0" and u16(opt) == 0x20B, "not a 64-bit program"
    sections = [struct.unpack_from("<8sIIII", b, opt + u16(pe + 20) + 40 * i) for i in range(u16(pe + 6))]


    def at(rva):
        for _, vsize, va, size, raw in sections:
            if va <= rva < va + max(vsize, size):
                return raw + rva - va
        raise SystemExit(f"bad address {rva:x}")


    def imports(directory, size, name):
        rva = u32(opt + 112 + 8 * directory)
        o = at(rva) if rva else None
        while o and u32(o + name):
            s = at(u32(o + name))
            yield b[s:b.index(b"\0", s)].decode().lower()
            o += size


    def debug_entries():
        """Where the entries lie that name a file with symbols (type 2, which begin with RSDS)."""
        rva, size = u32(opt + 112 + 8 * 6), u32(opt + 112 + 8 * 6 + 4)
        for entry in range(at(rva), at(rva) + size, 28) if rva else ():
            if u32(entry + 12) == 2 and b[u32(entry + 24):][:4] == b"RSDS":
                yield u32(entry + 20)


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
    symbols = [b[at(rva) + 24:b.index(b"\0", at(rva) + 24)].decode("utf-8", "replace") for rva in debug_entries()]
    print("symbols:", ", ".join(symbols))
    # The file itself lies beside the program, and is kept with it.
    if symbols != [pathlib.PurePath(name).with_suffix(".pdb").name] or not has_symbols:
        bad.append("not just its own symbols")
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
