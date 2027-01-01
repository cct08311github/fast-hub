"""python3 -m unittest discover -s tools"""
import sys, tempfile, unittest
from pathlib import Path
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import licences
from licences import Problem, choose, licence_dir, linked_packages, notices, render

ALLOWED = ["MIT", "Apache-2.0", "BSD-3-Clause", "Unicode-3.0", "Unlicense"]
# Scratch folders stay inside the project.
WORK = Path(__file__).resolve().parent.parent / ".work"


def scratch():
    WORK.mkdir(exist_ok=True)
    return tempfile.TemporaryDirectory(dir=WORK)


class Licences(unittest.TestCase):
    def test_one_of_a_choice_and_all_of_a_sum(self):
        self.assertEqual(choose("Apache-2.0 OR MIT", ALLOWED), ["MIT"])
        self.assertEqual(choose("MIT/Apache-2.0", ALLOWED), ["MIT"])
        self.assertEqual(choose("Unlicense OR MIT", ALLOWED), ["MIT"])
        self.assertEqual(choose("(Apache-2.0 OR MIT) AND BSD-3-Clause", ALLOWED), ["MIT", "BSD-3-Clause"])
        self.assertIsNone(choose("GPL-3.0-only", ALLOWED))
        self.assertIsNone(choose("MIT AND GPL-3.0-only", ALLOWED))

    def test_malformed_terms_do_not_hide_after_an_allowed_licence(self):
        for expression in ["MIT missing", "MIT)", "(MIT", "MIT OR", "MIT AND", "MIT WITH", "MIT OR ()", "(MIT) WITH x", "MIT OR AND"]:
            with self.subTest(expression=expression), self.assertRaises(Problem):
                choose(expression, ALLOWED)
        self.assertIsNone(choose("MIT WITH exception", ALLOWED))
        self.assertEqual(choose("MIT WITH exception OR Apache-2.0", ALLOWED), ["Apache-2.0"])

    def test_missing_program_cannot_give_an_empty_list(self):
        with self.assertRaises(Problem):
            linked_packages({"packages": [], "resolve": {"nodes": []}, "workspace_members": []})

    def test_only_what_ends_up_in_the_program_is_listed(self):
        def package(name, kind="lib"):
            return {"id": name, "name": name, "targets": [{"kind": [kind]}]}

        def node(name, *deps):
            return {"id": name, "deps": [{"pkg": p, "dep_kinds": [{"kind": k}]} for p, k in deps]}

        meta = {
            "workspace_members": ["fasthub"],
            "packages": [package("fasthub", "bin"), package("linked"), package("tests"), package("builder"),
                         package("macro", "proc-macro"), package("behind-macro")],
            "resolve": {"nodes": [
                node("fasthub", ("linked", None), ("tests", "dev"), ("builder", "build"), ("macro", None)),
                node("linked"), node("tests"), node("builder"), node("macro", ("behind-macro", None)),
                node("behind-macro"),
            ]},
        }
        self.assertEqual(sorted(p["name"] for p in linked_packages(meta)), ["linked", "macro"])

    def test_only_the_adopted_text_is_taken(self):
        files = {"license-mit": "M\r\n", "LICENSE-APACHE": "A", "COPYRIGHT": "C"}
        self.assertEqual(notices("a 1.0.0", "MIT OR Apache-2.0", files, ALLOWED), (["MIT"], ["M", "C"]))

    def test_a_missing_file_fails_and_names_the_crate(self):
        for files in [{}, {"LICENSE-APACHE": "A"}, {"LICENSE-MIT": " \n"}]:
            with self.assertRaisesRegex(Problem, "a 1.0.0: no licence file for MIT"):
                notices("a 1.0.0", "MIT OR Apache-2.0", files, ALLOWED)
        with self.assertRaisesRegex(Problem, "a 1.0.0.*not allowed"):
            notices("a 1.0.0", "GPL-3.0-only", {"LICENSE": "G"}, ALLOWED)
        with self.assertRaisesRegex(Problem, "a 1.0.0: no licence expression"):
            notices("a 1.0.0", None, {"LICENSE": "x"}, ALLOWED)

    def test_output_does_not_depend_on_order_and_merges_equal_texts(self):
        entries = [("b 1", "d", ["same"]), ("a 1", "d", ["same", "own"])]
        out = render([("s", entries)])
        self.assertEqual(out, render([("s", entries[::-1])]))
        self.assertEqual(out.count("\nsame\n"), 1)
        self.assertIn("[1] a 1、b 1", out)
        self.assertLess(out.index("- a 1"), out.index("- b 1"))

    def test_only_the_pinned_shared_crates_inherit_the_repository_licence(self):
        url = "git+https://github.com/cct08311github/fast-common"
        rev = "a" * 40
        with scratch() as d:
            root = Path(d) / "common"
            deep, near = root / "protocol/rust", root / "ui"
            deep.mkdir(parents=True)
            near.mkdir()
            p = {"name": "fast-protocol", "license": "MIT", "source": f"{url}?rev={rev}#{rev}"}
            ocr = dict(p, name="fast-ocr")
            wire = root / "ocr/rust"
            wire.mkdir(parents=True)
            with self.assertRaisesRegex(Problem, "no LICENSE"):
                licence_dir(p, deep)
            with self.assertRaisesRegex(Problem, "no LICENSE"):
                licence_dir(ocr, wire)
            (root / "LICENSE").write_text("M", encoding="utf-8")
            self.assertEqual(licence_dir(p, deep), root)
            self.assertEqual(licence_dir(ocr, wire), root)
            for name in ["fast-log", "fast-look", "fast-ui"]:
                self.assertEqual(licence_dir(dict(p, name=name), near), root)
            self.assertEqual(licence_dir(dict(p, name="another"), deep), deep)
            # Not more than two folders up.
            with self.assertRaises(Problem):
                licence_dir(p, root / "a/b/c")
            for source in [None, url, f"{url}-other?rev={rev}#{rev}", f"{url}?rev={rev}#" + "b" * 40]:
                with self.assertRaises(Problem):
                    licence_dir(dict(p, source=source), deep)
                with self.assertRaises(Problem):
                    licence_dir(dict(ocr, source=source), wire)
            with self.assertRaises(Problem):
                licence_dir(dict(p, license="MIT OR Apache-2.0"), deep)
            with self.assertRaises(Problem):
                licence_dir(dict(ocr, license="MIT OR Apache-2.0"), wire)


class StandardLibrarySupplement(unittest.TestCase):
    commit = "2d8144b7880597b6e6d3dfd63a9a9efae3f533d3"
    compiler = f"rustc 1.97.0\ncommit-hash: {commit}\nrelease: 1.97.0\n"
    files = ("compiler-builtins-LICENSE.txt", "libm-LICENSE.txt")

    def generated(self, compiler=None):
        # Test the final bytes, without invoking Cargo or requiring a local Rust installation.
        if compiler is None:
            compiler = self.compiler
        with mock.patch.object(licences, "crates", return_value=[]), \
                mock.patch.object(licences, "standard_library", return_value=[]), \
                mock.patch.object(licences, "run", return_value=compiler):
            return licences.generate()

    def test_each_original_notice_is_included_once_with_its_source(self):
        output = self.generated()
        for name, source in zip(self.files, ("LICENSE.txt", "libm/LICENSE.txt")):
            with self.subTest(name=name):
                original = (Path(__file__).parent / "licenses" / name).read_bytes()
                self.assertEqual(output.count(original), 1)
                url = f"https://github.com/rust-lang/rust/blob/{self.commit}/library/compiler-builtins/{source}"
                self.assertEqual(output.count(url.encode()), 1)

    def test_missing_or_changed_bytes_stop_generation(self):
        read = Path.read_bytes
        for name in self.files:
            for missing in (True, False):
                def altered(path):
                    if path.name != name:
                        return read(path)
                    if missing:
                        raise FileNotFoundError(name)
                    return read(path).replace(b"\n", b"\r\n", 1)

                with self.subTest(name=name, missing=missing), mock.patch.object(Path, "read_bytes", altered), \
                        self.assertRaisesRegex(Problem, name):
                    self.generated()

    def test_wrong_rust_release_or_revision_stops_generation(self):
        for compiler in ("", self.compiler.replace("1.97.0", "1.97.1"), self.compiler.replace(self.commit, "0" * 40)):
            with self.subTest(compiler=compiler), self.assertRaisesRegex(Problem, "Rust 1.97.0"):
                self.generated(compiler)

    def test_changed_project_pin_stops_generation_even_with_the_old_compiler(self):
        config = {"toolchain": {"channel": "1.98.0"}, "licenses": {"allow": ALLOWED}}
        with mock.patch.object(licences.tomllib, "loads", return_value=config), \
                self.assertRaisesRegex(Problem, "Rust 1.97.0"):
            self.generated()

    def test_supplement_does_not_authorize_a_dependency(self):
        expression = "MIT AND Apache-2.0 WITH LLVM-exception AND (MIT OR Apache-2.0)"
        self.assertIsNone(choose(expression, ALLOWED))
        with self.assertRaisesRegex(Problem, "not allowed"):
            notices("compiler_builtins 0.1.160", expression, {"LICENSE.txt": "other source"}, ALLOWED)


if __name__ == "__main__":
    unittest.main()
