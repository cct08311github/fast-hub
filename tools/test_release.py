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

sys.dont_write_bytecode = True
TOOLS = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(TOOLS))
import make_release
from test_portable import sample_build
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
        source.mkdir(exist_ok=True)
        for name, content in files.items():
            (source / name).write_bytes(content)
        return self.invoke(product, version, source, self.releases, options, sign)

    def invoke(self, product, version, source, to, options=(), sign=SIGN):
        self.signed = self.work / "signed"
        return subprocess.run([sys.executable, TOOLS / "make_release.py", *options, product, version, source,
                               to, "--", sys.executable, "-c", sign, self.signed],
                              capture_output=True, text=True, errors="replace")

    def assert_refused(self, done, says):
        self.assertNotEqual(done.returncode, 0)
        self.assertIn(says, done.stderr)
        self.assertFalse(self.signed.exists(), "the command that signs was run")
        self.assertFalse(self.releases.exists() and list(self.releases.iterdir()))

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

    def test_bad_arguments_leave_every_existing_file_alone(self):
        source, to = self.work / "source", self.work / "out"
        source.mkdir()
        to.mkdir()
        (source / "FastHub.exe").write_bytes(b"sample")
        for location in (self.work, source, to):
            for ending in ("zip", "fastsig"):
                (location / ("FastHub-1.0.0." + ending)).write_bytes(b"keep")

        def snapshot():
            return {p: p.read_bytes() if p.is_file() else None for p in self.work.rglob("*")}

        before = snapshot()
        for product, version, destination, reason in [
            ("../FastHub", "1.0.0", to, "product"),
            ("FastHub", "1.0/0", to, "version"),
            ("FastHub", "1.0.0", source, "outside"),
            ("FastHub", "1.0.0", source / "other" / ".." / "out", "outside"),
        ]:
            with self.subTest(product=product, version=version, path=destination):
                done = self.invoke(product, version, source, destination)
                self.assertNotEqual(done.returncode, 0)
                self.assertIn(reason, done.stderr)
                self.assertEqual(snapshot(), before)

    def test_names_are_ascii_and_the_main_program_is_required(self):
        self.assert_refused(self.make("FastPdf", {"readme.txt": b"text"}), "main program")
        for letter in "\u0130\u0131\u017f\u212a":
            with self.subTest(codepoint=ord(letter)):
                # Use a path in memory. Some filesystems normalize these names.
                self.assertIsNone(make_release.PART.fullmatch(letter + ".txt"))

    def test_checked_program_uses_its_own_version_and_symbols(self):
        # A signed release names three parts, so it fits only a program whose fourth part is 0.
        exe, pdb = sample_build(build=0)
        files = {"FastHub.exe": exe, "FastHub.pdb": pdb}
        self.assert_refused(self.make("FastHub", files), "file or product version")
        different = pdb.copy()
        different[-512 + 8] ^= 1
        self.assert_refused(self.make("FastHub", {**files, "FastHub.pdb": different}, version="1.2.3"),
                            "PDB does not match")
        done = self.make("FastHub", files, version="1.2.3")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertTrue(self.signed.exists())
        with zipfile.ZipFile(self.releases / "FastHub-1.2.3.zip") as archive:
            self.assertEqual(archive.namelist(), ["FastHub.exe"])

    def test_invalid_contents_do_not_displace_an_existing_pair(self):
        target = self.work / "releases"
        target.mkdir()
        pair = [target / f"FastHub-1.0.0.{ext}" for ext in ("zip", "fastsig")]
        for path in pair:
            path.write_bytes(b"keep")
        done = self.make("FastHub", {"FastHub.exe": NOT_A_PROGRAM, "FastHub.pdb": b"symbols"})
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("could not be checked", done.stderr)
        self.assertFalse(self.signed.exists())
        self.assertEqual(set(target.iterdir()), set(pair))
        self.assertTrue(all(path.read_bytes() == b"keep" for path in pair))

    def test_a_valid_input_cannot_replace_an_existing_version(self):
        target = self.work / "releases"
        target.mkdir()
        pair = [target / f"FastPdf-1.0.0.{ext}" for ext in ("zip", "fastsig")]
        for path in pair:
            path.write_bytes(b"keep")
        done = self.make("FastPdf", {"FastPdf.exe": b"program"})
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("new output folder", done.stderr)
        self.assertFalse(self.signed.exists())
        self.assertTrue(all(path.read_bytes() == b"keep" for path in pair))

    def test_a_signing_command_that_fails_leaves_nothing(self):
        done = self.make("FastPdf", {"FastPdf.exe": b"program"}, sign="import sys; sys.exit(3)")
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual(list(self.releases.iterdir()), [])

    def test_an_old_signature_does_not_stay_beside_a_new_archive(self):
        releases = self.work / "releases"
        releases.mkdir()
        old = releases / "FastPdf-1.0.0.fastsig"
        old.write_bytes(b"old")
        for command in ("import sys; sys.exit(3)", SIGN):
            with self.subTest(command=command):
                done = self.make("FastPdf", {"FastPdf.exe": b"program"}, sign=command)
                self.assertNotEqual(done.returncode, 0)
                self.assertIn("new output folder", done.stderr)
                self.assertFalse(self.signed.exists())
                self.assertEqual(list(releases.iterdir()), [old])
                self.assertEqual(old.read_bytes(), b"old")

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
