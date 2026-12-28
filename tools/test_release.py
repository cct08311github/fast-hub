"""What make_release.py signs and what it does not. Runs on any system: python3 tools/test_release.py"""
import hashlib
import json
import pathlib
import subprocess
import sys
import tempfile
import unittest
import zipfile
import zlib

TOOLS = pathlib.Path(__file__).resolve().parent
# Stands for the command that signs: notes that it ran, and gives a signature that is well formed (r = s = 1).
SIGN = "import pathlib, sys; pathlib.Path(sys.argv[1]).write_bytes(sys.stdin.buffer.read()); " \
       "sys.stdout.buffer.write(bytes([0x30, 6, 2, 1, 1, 2, 1, 1]))"
NOT_A_PROGRAM = b"MZ" + bytes(200)


class MakeRelease(unittest.TestCase):
    def setUp(self):
        target = TOOLS.parent / "target"
        target.mkdir(exist_ok=True)
        folder = tempfile.TemporaryDirectory(dir=target)
        self.addCleanup(folder.cleanup)
        self.work = pathlib.Path(folder.name)

    def make(self, product, files, *options, version="1.0.0", sign=SIGN):
        source, self.releases = self.work / "source", self.work / "releases"
        source.mkdir()
        for name, content in files.items():
            (source / name).write_bytes(content)
        self.signed = self.work / "signed"
        return subprocess.run([sys.executable, TOOLS / "make_release.py", *options, product, version, source,
                               self.releases, "--", sys.executable, "-c", sign, self.signed],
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

    def test_a_version_that_would_be_refused_leaves_nothing(self):
        done = self.make("FastPdf", {"FastPdf.exe": b"program"}, version="1.0")
        self.assert_refused(done, "not signed because of the version")

    def test_a_signing_command_that_fails_leaves_nothing(self):
        done = self.make("FastPdf", {"FastPdf.exe": b"program"}, sign="import sys; sys.exit(3)")
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual(list(self.releases.iterdir()), [])

    def test_an_old_signature_does_not_stay_beside_a_new_archive(self):
        releases = self.work / "releases"
        releases.mkdir()
        (releases / "FastPdf-1.0.0.fastsig").write_bytes(b"old")
        done = self.make("FastPdf", {"FastPdf.exe": b"program"}, sign="import sys; sys.exit(3)")
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual(list(releases.iterdir()), [])

    def test_what_is_signed_describes_the_archive_that_was_written(self):
        done = self.make("FastPdf", {"FastPdf.exe": b"program", "data.txt": b"data" * 100})
        self.packed(done, "FastPdf")
        data = (self.releases / "FastPdf-1.0.0.zip").read_bytes()
        about = json.loads(self.signed.read_bytes().split(b"\n", 1)[1])
        self.assertEqual(about["archive"], {"size": len(data), "sha256": hashlib.sha256(data).hexdigest()})
        with zipfile.ZipFile(self.releases / "FastPdf-1.0.0.zip") as archive:
            for file in about["files"]:
                content = archive.read(file["path"])
                self.assertEqual(file["sha256"], hashlib.sha256(content).hexdigest())
                packed = data[file["offset"]:file["offset"] + file["packed"]]
                self.assertEqual(zlib.decompress(packed, -15), content)


if __name__ == "__main__":
    unittest.main()
