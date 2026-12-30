"""What make_portable.py packs and what it does not. Runs on any system: python3 tools/test_portable.py"""
import contextlib
import hashlib
import io
import pathlib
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


class MakePortable(unittest.TestCase):
    def setUp(self):
        target = TOOLS.parent / "target"
        target.mkdir(exist_ok=True)
        folder = tempfile.TemporaryDirectory(dir=target)
        self.addCleanup(folder.cleanup)
        self.work = pathlib.Path(folder.name)
        self.out = self.work / "out"
        name = f"FastHub-{make_portable.version()}-win-x64"
        self.names = [name + ".md", name + ".zip", name + ".zip.sha256"]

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
        self.out.mkdir()
        for name in self.names:
            (self.out / name).write_bytes(b"old")
        with self.assertRaises(SystemExit) as refused:
            self.make(program)
        self.assertIn(says, str(refused.exception.code))
        self.assertEqual(list(self.out.iterdir()), [])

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
        self.assertIn(self.names[1], page.decode("utf-8"))
        self.assertNotIn(b"{", page)
        self.assertNotIn(b"\r", page)

        with zipfile.ZipFile(io.BytesIO(packed)) as archive:
            texts = ["FastHub/使用說明.txt", "FastHub/LICENSE.txt", "FastHub/THIRD-PARTY-LICENSES.txt"]
            self.assertEqual(archive.namelist(), ["FastHub/FastHub.exe", *texts])
            self.assertEqual(archive.read("FastHub/FastHub.exe"), program.read_bytes())
            guide = archive.read("FastHub/使用說明.txt").decode("utf-8-sig")
            self.assertIn(f"certutil -hashfile {self.names[1]} SHA256", guide)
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
        with mock.patch.object(make_portable, "version", return_value="2.3.4"), \
                mock.patch.object(make_portable.check_exe, "problems", return_value=[]):
            self.make(self.program())
        name = "FastHub-2.3.4-win-x64.zip"
        with zipfile.ZipFile(self.out / name) as archive:
            guide = archive.read("FastHub/使用說明.txt").decode("utf-8-sig")
            self.assertIn(f"certutil -hashfile {name} SHA256", guide)


if __name__ == "__main__":
    unittest.main()
