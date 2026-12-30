"""What make_portable.py packs and what it does not. Runs on any system: python3 tools/test_portable.py"""
import contextlib
import hashlib
import io
import pathlib
import struct
import sys
import tempfile
import unittest
import zipfile
from unittest import mock

sys.dont_write_bytecode = True
TOOLS = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(TOOLS))
import make_portable

NOT_A_PROGRAM = b"MZ" + bytes(200)
BOM = b"\xef\xbb\xbf"
REPOSITORY = make_portable.ROOT


def sample_build(build=4):
    """Small metadata-only PE and PDB fixtures. No code, files from a build or signing tools are needed."""
    exe = bytearray(2048)
    exe[:2] = b"MZ"
    struct.pack_into("<I", exe, 60, 128)
    struct.pack_into("<4sHH", exe, 128, b"PE\0\0", 0x8664, 1)
    struct.pack_into("<H", exe, 128 + 20, 240)
    opt = 128 + 24
    struct.pack_into("<H", exe, opt, 0x20b)
    struct.pack_into("<H", exe, opt + 70, 0x4160)
    struct.pack_into("<I", exe, opt + 108, 16)
    # One section. Only in this fixture do the raw and virtual offsets coincide.
    struct.pack_into("<8sIIII", exe, opt + 240, b".rdata", 1536, 512, 1536, 512)
    for index, start, length in [(2, 512, 256), (6, 768, 56), (10, 1024, 128)]:
        struct.pack_into("<II", exe, opt + 112 + 8 * index, start, length)
    for offset, key, next_ in [(0, 16, 24 | 1 << 31), (24, 1, 48 | 1 << 31), (48, 1033, 72)]:
        struct.pack_into("<HII", exe, 512 + offset + 14, 1, key, next_)
    struct.pack_into("<II", exe, 512 + 72, 608, 92)
    struct.pack_into("<3H32s", exe, 608, 92, 52, 0, "VS_VERSION_INFO\0".encode("utf-16le"))
    struct.pack_into("<6I", exe, 648, 0xfeef04bd, 0x10000, 0x10002, 3 << 16 | build, 0x10002, 3 << 16 | build)
    struct.pack_into("<4I", exe, 768 + 12, 2, 36, 832, 832)
    struct.pack_into("<4I", exe, 796 + 12, 20, 4, 880, 880)
    guid = bytes(range(16))
    struct.pack_into("<4s16sI12s", exe, 832, b"RSDS", guid, 7, b"FastHub.pdb\0")
    struct.pack_into("<I", exe, 880, 1)
    struct.pack_into("<H", exe, 1024 + 0x4e, 0x800)
    pdb = bytearray(512 * 7)
    pdb[:32] = b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0"
    struct.pack_into("<6I", pdb, 32, 512, 1, 7, 20, 0, 3)
    struct.pack_into("<I", pdb, 3 * 512, 4)
    struct.pack_into("<5I", pdb, 4 * 512, 2, 28, 28, 5, 6)
    struct.pack_into("<3I16s", pdb, 6 * 512, 20000404, 0, 7, guid)
    return exe, pdb


class MakePortable(unittest.TestCase):
    def setUp(self):
        target = TOOLS.parent / "target"
        target.mkdir(exist_ok=True)
        folder = tempfile.TemporaryDirectory(dir=target)
        self.addCleanup(folder.cleanup)
        self.work = pathlib.Path(folder.name)
        self.use_an_unreleased_copy()
        self.out = self.work / "out"
        name = f"FastHub-{make_portable.version()}-win-x64"
        self.names = [name + ".md", name + ".zip", name + ".zip.sha256"]

    def use_an_unreleased_copy(self):
        """Packs from a copy of the real files whose page is not to be released yet. The heading of the real page changes
        with each release, and only fits the real version, not the ones these tests pretend."""
        root = self.work / "repository"
        for name in ("tools/下載頁.md", "tools/使用說明.txt", "LICENSE", "THIRD-PARTY-LICENSES.txt", ".cargo/config.toml",
                     "crates/app/Cargo.toml"):
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_bytes((REPOSITORY / name).read_bytes())
        page = root / "tools" / "下載頁.md"
        page.write_bytes("## 尚未發佈\n".encode("utf-8") + page.read_bytes().split(b"\n", 1)[1])
        patch = mock.patch.object(make_portable, "ROOT", root)
        patch.start()
        self.addCleanup(patch.stop)

    def program(self, name="FastHub.exe", content=NOT_A_PROGRAM, symbols=True):
        program = self.work / name
        program.write_bytes(content)
        if symbols:
            program.with_suffix(".pdb").write_bytes(b"symbols")
        return program

    def make(self, program):
        with contextlib.redirect_stdout(io.StringIO()) as said:
            make_portable.main([str(program), str(self.out)])
        return said.getvalue()

    def assert_refused(self, program, says):
        """Also what an earlier run left is gone then."""
        self.out.mkdir(exist_ok=True)
        base = f"FastHub-{make_portable.version()}-win-x64"
        for suffix in (".zip", ".zip.sha256", ".md"):
            (self.out / (base + suffix)).write_bytes(b"old")
        with self.assertRaises(SystemExit) as refused:
            self.make(program)
        self.assertIn(says, str(refused.exception.code))
        self.assertEqual(list(self.out.iterdir()), [])

    def test_the_real_page_fits_the_real_version(self):
        """The page and the guide have their placeholders, and the heading of the page goes with the version."""
        with mock.patch.object(make_portable, "ROOT", REPOSITORY), \
                mock.patch.object(make_portable, "checked", return_value=NOT_A_PROGRAM):
            release = make_portable.version()
            self.make(self.program())
        name = f"FastHub-{release}-win-x64"
        real = (REPOSITORY / "tools" / "下載頁.md").read_text(encoding="utf-8-sig")
        page = (self.out / (name + ".md")).read_text(encoding="utf-8")
        self.assertEqual(page.split("\n")[0], real.split("\n")[0])
        self.assertIn(name + ".zip", page)
        self.assertIn(hashlib.sha256((self.out / (name + ".zip")).read_bytes()).hexdigest(), page)

    def test_only_the_application_version_is_used(self):
        app, cargo = self.work / "crates" / "app", self.work / ".cargo"
        app.mkdir(parents=True)
        cargo.mkdir()
        (self.work / "Cargo.toml").write_text('[workspace.package]\nversion = "9.9.9"', encoding="utf-8")
        manifest, config = app / "Cargo.toml", cargo / "config.toml"

        def given(full, short="1.2.3"):
            manifest.write_text(f'[package]\nversion = "{short}"', encoding="utf-8")
            config.write_text(f'[env]\nFAST_VERSION = {{ value = "{full}", force = true }}', encoding="utf-8")

        with mock.patch.object(make_portable, "ROOT", self.work):
            given("1.2.3.4")
            self.assertEqual(make_portable.version(), "1.2.3.4")
            for full in ["1.2.3", "1.2.3.4.5", "1.2.3.04", "01.2.3.4", "1.2.3.４", "65536.2.3.4", "1.2.3.4-dev", ""]:
                with self.subTest(full=full), self.assertRaisesRegex(SystemExit, "application version"):
                    given(full, full.rsplit(".", 1)[0])
                    make_portable.version()
            for short in ["1.2.4", "1.2", "9.9.9"]:
                with self.subTest(short=short), self.assertRaisesRegex(SystemExit, "does not begin with"):
                    given("1.2.3.4", short)
                    make_portable.version()
            for broken in ["", "[env]\n", '[env]\nFAST_VERSION = "1.2.3.4"', "[env"]:
                with self.subTest(config=broken), self.assertRaisesRegex(SystemExit, "unreadable"):
                    given("1.2.3.4")
                    config.write_text(broken, encoding="utf-8")
                    make_portable.version()
            for missing in [config, manifest]:
                with self.subTest(missing=missing.name), self.assertRaisesRegex(SystemExit, "unreadable"):
                    given("1.2.3.4")
                    missing.unlink()
                    make_portable.version()

    def test_the_two_versions_and_debug_information_are_required(self):
        exe, symbols = sample_build()

        def check(binary, pdb):
            with contextlib.redirect_stdout(io.StringIO()):
                return make_portable.check_exe.problems(bytes(binary), "FastHub.exe", True,
                                                        expected_version="1.2.3.4", pdb=bytes(pdb))

        self.assertEqual(check(exe, symbols), [])
        for at, reason in [(656, "file or product version"), (668, "file or product version"),
                           (880, "CET"), (836, "PDB"), (852, "PDB"), (856, "not just its own symbols"),
                           (1024 + 0x4e, "DependentLoadFlags")]:
            with self.subTest(offset=at):
                changed = exe.copy()
                changed[at] ^= 1
                self.assertIn(reason, " ".join(check(changed, symbols)))
        for offset in [8, 12]:
            changed = symbols.copy()
            changed[6 * 512 + offset] ^= 1
            self.assertIn("PDB does not match this build", check(exe, changed))
        for at in [32, 44, 48 + 4, 3 * 512, 4 * 512 + 16]:
            changed = symbols.copy()
            struct.pack_into("<I", changed, at, 0xffffffff)
            with self.subTest(offset=at), self.assertRaises((ValueError, struct.error)):
                check(exe, changed)

    def test_a_stale_build_cannot_be_packed_as_a_new_version(self):
        exe, symbols = sample_build()
        program = self.program(content=exe)
        program.with_suffix(".pdb").write_bytes(symbols)
        with mock.patch.object(make_portable, "version", return_value="1.2.3.5"):
            self.assert_refused(program, "file or product version")

    def test_matching_build_runs_all_the_packaging_checks(self):
        exe, symbols = sample_build()
        program = self.program(content=exe)
        program.with_suffix(".pdb").write_bytes(symbols)
        with mock.patch.object(make_portable, "version", return_value="1.2.3.4"):
            self.make(program)
        name = "FastHub-1.2.3.4-win-x64"
        self.assertEqual(sorted(p.name for p in self.out.iterdir()), [name + s for s in (".md", ".zip", ".zip.sha256")])
        self.assertNotIn("首版", (self.out / (name + ".md")).read_text(encoding="utf-8"))
        with zipfile.ZipFile(self.out / (name + ".zip")) as packed:
            self.assertEqual(packed.namelist(), ["FastHub/FastHub.exe", "FastHub/使用說明.txt",
                                                 "FastHub/LICENSE.txt", "FastHub/THIRD-PARTY-LICENSES.txt"])
            self.assertEqual(packed.read("FastHub/FastHub.exe"), exe)

    def test_missing_download_fields_leave_no_package(self):
        exe, symbols = sample_build()
        program = self.program(content=exe)
        program.with_suffix(".pdb").write_bytes(symbols)
        folder = self.work / "tools"
        folder.mkdir()
        for guide, page in [("missing", "{zip} {sha256}"), ("{zip}", "{sha256}"), ("{zip}", "{zip}")]:
            (folder / "使用說明.txt").write_text(guide, encoding="utf-8")
            (folder / "下載頁.md").write_text(page, encoding="utf-8")
            with self.subTest(guide=guide, page=page), mock.patch.object(make_portable, "ROOT", self.work), \
                    mock.patch.object(make_portable, "version", return_value="1.2.3.4"):
                self.assert_refused(program, "missing download placeholder")

    def headed_page(self, first_line):
        """A packaged run of version 1.2.3 with this download page."""
        folder = self.work / "tools"
        folder.mkdir(exist_ok=True)
        (folder / "使用說明.txt").write_text("{zip}", encoding="utf-8")
        (folder / "下載頁.md").write_bytes(f"{first_line}{{zip}} {{sha256}}\n".encode("utf-8"))
        for name in ("LICENSE", "THIRD-PARTY-LICENSES.txt"):
            (self.work / name).write_text("terms", encoding="utf-8")
        return mock.patch.multiple(make_portable, ROOT=self.work, version=mock.Mock(return_value="1.2.3.4"),
                                   checked=mock.Mock(return_value=NOT_A_PROGRAM))

    def test_an_unreleased_or_matching_heading_is_packed(self):
        for heading in ("## 尚未發佈\n\n", "## 尚未發佈\r\n\r\n", "## 1.2.3.4\n\n", "## 1.2.3.4\u3000第一版\n\n",
                        "## 1.2.3.4\u3000第一版\r\n"):
            with self.subTest(heading=heading), self.headed_page(heading):
                self.make(self.program())
                page = (self.out / "FastHub-1.2.3.4-win-x64.md").read_text(encoding="utf-8")
                self.assertEqual(page.split("\n")[0], heading.splitlines()[0])

    def test_another_or_missing_heading_leaves_no_package(self):
        for heading in ("## 1.2.3.5\n\n", "## 1.2.3.40\n\n", "## 1.2.3\n\n", "## 1.2.3.4 第一版\n\n", "## 尚未發佈\u3000第一版\n\n",
                        "# 1.2.3\n\n", "\n## 1.2.3.4\n\n", ""):
            with self.subTest(heading=heading), self.headed_page(heading):
                self.assert_refused(self.program(), "download page is not headed")

    def test_corrupt_symbols_or_invalid_resources_leave_no_package(self):
        exe, symbols = sample_build()
        program = self.program(content=exe)
        with mock.patch.object(make_portable, "version", return_value="1.2.3.4"):
            self.assert_refused(program, "could not be checked")
            for at, message in [(32, "invalid PDB block size"), (3 * 512, "invalid PDB page"),
                                (None, "invalid PDB block size")]:
                with self.subTest(symbols=at):
                    broken = symbols.copy()
                    if at is None:
                        broken.pop()
                    else:
                        struct.pack_into("<I", broken, at, 0xffffffff)
                    program.with_suffix(".pdb").write_bytes(broken)
                    self.assert_refused(program, message)
            program.with_suffix(".pdb").write_bytes(symbols)
            for at, message in [(128 + 4, "not a 64-bit x86 program"), (512 + 16, "ambiguous version resource"),
                                (512 + 72, "invalid version location"), (614, "invalid version header"),
                                (648, "invalid fixed file information"), (768 + 24, "invalid debug entry")]:
                with self.subTest(offset=at):
                    changed = exe.copy()
                    struct.pack_into("<I", changed, at, 0xffffffff)
                    program.write_bytes(changed)
                    self.assert_refused(program, message)

    def test_a_failed_build_does_not_remove_other_versions(self):
        self.out.mkdir()
        older = self.out / "FastHub-0.0.1-win-x64.zip"
        older.write_bytes(b"the previous release")
        with self.assertRaises(SystemExit):
            self.make(self.program())
        self.assertEqual(older.read_bytes(), b"the previous release")

    def test_a_different_pdb_is_not_packed(self):
        exe, symbols = sample_build()
        program = self.program(content=exe)
        symbols[-512 + 8] ^= 1
        program.with_suffix(".pdb").write_bytes(symbols)
        with mock.patch.object(make_portable, "version", return_value="1.2.3.4"):
            self.assert_refused(program, "PDB does not match")

    def test_what_is_not_a_program_is_not_packed(self):
        self.assert_refused(self.program(), "could not be checked")

    def test_a_program_with_another_name_is_not_packed(self):
        self.assert_refused(self.program("Other.exe"), "must be named FastHub.exe")

    def test_a_program_without_its_symbols_is_not_packed(self):
        self.assert_refused(self.program(symbols=False), "FastHub.pdb")

    def test_what_is_packed_and_told(self):
        program = self.program(content=b"the program\r\n\x00\n")
        with mock.patch.object(make_portable.check_exe, "problems", return_value=[]):
            said = self.make(program)
            first = {name: (self.out / name).read_bytes() for name in self.names}
            self.make(program)
        self.assertEqual(sorted(p.name for p in self.out.iterdir()), self.names)
        self.assertEqual({name: (self.out / name).read_bytes() for name in self.names}, first)

        page, packed, fingerprint = (first[name] for name in self.names)
        digest = hashlib.sha256(packed).hexdigest()
        self.assertEqual(fingerprint, f"{digest}  {self.names[1]}\n".encode("ascii"))
        self.assertEqual(said, f"{self.names[1]}  {digest}\n")
        self.assertIn(digest, page.decode("utf-8"))
        self.assertIn(f'certutil -hashfile "{self.names[1]}" SHA256', page.decode("utf-8"))
        self.assertNotIn(b"{", page)
        self.assertNotIn(b"\r", page)

        with zipfile.ZipFile(io.BytesIO(packed)) as archive:
            texts = ["FastHub/使用說明.txt", "FastHub/LICENSE.txt", "FastHub/THIRD-PARTY-LICENSES.txt"]
            self.assertEqual(archive.namelist(), ["FastHub/FastHub.exe", *texts])
            self.assertEqual(archive.read("FastHub/FastHub.exe"), program.read_bytes())
            guide = archive.read("FastHub/使用說明.txt").decode("utf-8-sig")
            self.assertIn(f'certutil -hashfile "{self.names[1]}" SHA256', guide)
            self.assertIn("新建", guide)
            self.assertIn("舊版", guide)
            for text in (r"%LOCALAPPDATA%\FastHub", "釘選", "另存", "只有你能讀取", "保留"):
                self.assertIn(text, guide)
            for text in ("Ctrl+N", "Ctrl+S", "權限", "快速鍵被占用", "重試剪貼簿監看", "6 秒內", "30 秒"):
                self.assertIn(text, guide)
            self.assertIn("vault", guide)
            self.assertNotIn("輸入「密碼」", guide)
            self.assertNotIn("{zip}", guide)
            for name in texts:
                text = archive.read(name)
                self.assertTrue(text.startswith(BOM), name)
                self.assertFalse(text[len(BOM):].startswith(BOM), name)
                self.assertIn(b"\r\n", text, name)
                self.assertNotIn(b"\r\r", text, name)
                self.assertEqual(text.count(b"\n"), text.count(b"\r\n"), name)
            self.assertEqual({info.create_system for info in archive.infolist()}, {0})

    def test_the_guide_follows_the_packaged_version(self):
        with mock.patch.object(make_portable, "version", return_value="2.3.4.5"), \
                mock.patch.object(make_portable.check_exe, "problems", return_value=[]):
            self.make(self.program())
        name = "FastHub-2.3.4.5-win-x64.zip"
        with zipfile.ZipFile(self.out / name) as archive:
            guide = archive.read("FastHub/使用說明.txt").decode("utf-8-sig")
            self.assertIn(f'certutil -hashfile "{name}" SHA256', guide)


if __name__ == "__main__":
    unittest.main()
