"""What make_release.py signs and what it does not. Runs on any system: python3 tools/test_release.py"""
import pathlib
import subprocess
import sys
import tempfile
import unittest
import zipfile

TOOLS = pathlib.Path(__file__).resolve().parent
# Stands for the command that signs: notes that it ran, and gives a signature that is well formed (r = s = 1).
SIGN = "import pathlib, sys; pathlib.Path(sys.argv[1]).touch(); sys.stdin.buffer.read(); " \
       "sys.stdout.buffer.write(bytes([0x30, 6, 2, 1, 1, 2, 1, 1]))"
NOT_A_PROGRAM = b"MZ" + bytes(200)


class MakeRelease(unittest.TestCase):
    def setUp(self):
        target = TOOLS.parent / "target"
        target.mkdir(exist_ok=True)
        folder = tempfile.TemporaryDirectory(dir=target)
        self.addCleanup(folder.cleanup)
        self.work = pathlib.Path(folder.name)

    def make(self, product, files, *options):
        source, self.releases = self.work / "source", self.work / "releases"
        source.mkdir()
        for name, content in files.items():
            (source / name).write_bytes(content)
        self.signed = self.work / "signed"
        return subprocess.run([sys.executable, TOOLS / "make_release.py", *options, product, "1.0.0", source,
                               self.releases, "--", sys.executable, "-c", SIGN, self.signed],
                              capture_output=True, text=True, errors="replace")

    def assert_refused(self, done, says):
        self.assertNotEqual(done.returncode, 0)
        self.assertIn(says, done.stderr)
        self.assertFalse(self.signed.exists(), "the command that signs was run")
        self.assertEqual(list(self.releases.iterdir()), [])

    def packed(self, done, product):
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertTrue(self.signed.exists())
        self.assertTrue((self.releases / f"{product}-1.0.0.fastsig").is_file())
        with zipfile.ZipFile(self.releases / f"{product}-1.0.0.zip") as archive:
            return archive.namelist()

    def test_a_program_that_does_not_pass_the_check_is_not_signed(self):
        done = self.make("FastSetup", {"FastSetup.exe": NOT_A_PROGRAM, "FastSetup.pdb": b"symbols"})
        self.assert_refused(done, "FastSetup.exe: could not be checked")

    def test_nothing_that_takes_the_test_key_is_signed(self):
        done = self.make("FastPdf", {"FastPdf.exe": b"..FASTSETUP-TEST-KEY.."})
        self.assert_refused(done, "takes releases signed with a test key")

    def test_symbols_are_left_out(self):
        done = self.make("FastPdf", {"FastPdf.exe": b"program", "FastPdf.PDB": b"symbols"})
        self.assertEqual(self.packed(done, "FastPdf"), ["FastPdf.exe"])
        self.assertIn("left out: FastPdf.PDB", done.stdout)

    def test_a_test_release_is_not_checked(self):
        done = self.make("FastSetup", {"FastSetup.exe": NOT_A_PROGRAM}, "--test")
        self.assertEqual(self.packed(done, "FastSetup"), ["FastSetup.exe"])
        self.assertIn("TEST RELEASE: the programs were not checked", done.stderr)


if __name__ == "__main__":
    unittest.main()
