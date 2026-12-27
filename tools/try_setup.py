"""Installs, updates and removes for real on Windows, and tries what must not work.

  try_setup.py <FastSetup.exe made for the test key> <private test key> <work folder>

Must run raised, on a computer that may be thrown away: it writes to Program Files\\Fast.
"""
import json
import os
import pathlib
import shutil
import subprocess
import sys

setup, key, work = (pathlib.Path(p).resolve() for p in sys.argv[1:4])
programs = pathlib.Path(os.environ["ProgramFiles"]) / "Fast"
releases = work / "releases"
here = pathlib.Path(__file__).parent
PDF = programs / "FastPdf"
report = programs / "_state" / "report.txt"


def release(product, version, files):
    source = work / "source"
    shutil.rmtree(source, ignore_errors=True)
    for name, content in files.items():
        path = source / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content if isinstance(content, bytes) else content.encode())
    shutil.rmtree(releases, ignore_errors=True)
    subprocess.run([sys.executable, here / "make_release.py", product, version, source, releases, "--",
                    "openssl", "dgst", "-sha256", "-sign", key], check=True)


def run(*arguments, program=setup):
    done = subprocess.run([program, *arguments], capture_output=True, timeout=120)
    text = (done.stdout + done.stderr).decode("utf-8", "replace")
    print(f"> {' '.join(map(str, arguments))}: {done.returncode}\n{text}", flush=True)
    return done.returncode, text


def expect(code, *arguments, says="", program=setup):
    result, text = run(*arguments, program=program)
    assert result == code and says in text, f"expected {code} and {says!r}"


def powershell(command):
    return subprocess.run(["powershell", "-NoProfile", "-Command", command], capture_output=True, text=True,
                          check=True).stdout.strip()


def acl(path):
    return json.loads(powershell(
        f"$a = Get-Acl -LiteralPath '{path}'; @{{owner=$a.Owner; closed=$a.AreAccessRulesProtected; "
        "rules=@($a.Access | % { $_.IdentityReference.Value + '|' + $_.FileSystemRights })} | ConvertTo-Json -Depth 4"))


assert not programs.exists(), f"{programs} is there already"

# Install, and see who owns the result and who may change it.
release("FastPdf", "1.9.0", {"FastPdf.exe": "nine", "ocr/data.bin": b"\0" * 300_000})
expect(0, "list", releases, says="FastPdf 1.9.0")
code, text = run("install", releases, "FastPdf")
assert code == 0 and "已安裝" in text
# The report begins with the number of the process that wrote it, which the user does not see.
writer = report.read_text("utf-8").split("\n")[0]
assert writer.isdigit() and writer not in text.splitlines()
assert (PDF / "ocr/data.bin").read_bytes() == b"\0" * 300_000
for path in (programs, PDF, PDF / "FastPdf.exe", PDF / "ocr", PDF / "ocr/data.bin", programs / "_state/FastPdf.fastsig"):
    about = acl(path)
    print(path, about)
    assert about["owner"] == "BUILTIN\\Administrators"
    users = [rule for rule in about["rules"] if rule.startswith("BUILTIN\\Users|")]
    assert users and all(not any(word in rule for word in ("Write", "Modify", "FullControl")) for rule in users)
    if path != programs / "_state/FastPdf.fastsig":
        assert any("ALL APPLICATION PACKAGES" in rule for rule in about["rules"])
assert not (programs / "_incoming").exists()

# What went wrong is in the log of the user, by a number and without the folder.
log = pathlib.Path(os.environ["LOCALAPPDATA"]) / "FastSetup" / "Logs" / "errors.log"


def noted(*what, says=""):
    """The lines that the given run adds to the log."""
    before = len(log.read_bytes()) if log.exists() else 0
    expect(*what, says=says)
    lines = log.read_bytes()[before:].decode() if log.exists() else ""
    print(lines)
    return lines


# Starting a log makes its folder, even when nothing is written.
def unlogged(*what):
    """Runs and shows that no log was started."""
    folder = log.parent.parent
    aside = folder.with_name(folder.name + ".aside")
    assert not aside.exists(), f"{aside} is there already"
    folder.rename(aside)

    def put_back():
        if folder.exists():
            shutil.rmtree(folder)  # made by this run
        aside.rename(folder)

    try:
        expect(*what)
        assert not folder.exists(), f"a log was started: {folder} was made again"
    except BaseException:
        # What went wrong first stays the error that is seen.
        try:
            put_back()
        except OSError as error:
            print(f"could not put {folder} back from {aside}: {error}", flush=True)
        raise
    put_back()


missing = noted(2, "list", work / "nobody has this")
assert log.exists(), ("there is no error log: FastSetup writes none when it was raised through UAC, so this script "
                      "needs a computer like the build machine, where UAC does not split the administrator's rights")
assert missing.count("\n") == 1 and "nobody" not in missing
assert "kind=error stage=Setup at=setup/user.rs:" in missing and "code=0x00000003" in missing
# What FastSetup answers in its own words is no error of the program.
assert noted(2, "install", releases, "Nobody") == ""
assert noted(0, "list", releases) == ""
# What list cannot read is shown, and noted without its name.
(work / "unreadable" / "nobody.fastsig").mkdir(parents=True)
unread = noted(0, "list", work / "unreadable")
assert unread.count("\n") == 1 and "stage=Setup at=setup/user.rs:" in unread and "nobody" not in unread

# A program that is running is not replaced, and nothing is changed.
program = pathlib.Path(os.environ["SystemRoot"], "System32", "cmd.exe").read_bytes()
release("FastPdf", "1.10.0", {"FastPdf.exe": program})
expect(0, "install", releases, "FastPdf")
running = subprocess.Popen([PDF / "FastPdf.exe"], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL)
release("FastPdf", "1.11.0", {"FastPdf.exe": "eleven"})
assert running.poll() is None
# Nor is what it may not do, which it tells.
assert noted(1, "install", releases, "FastPdf", says="仍在使用中") == ""
assert noted(1, "remove", "FastPdf", says="仍在使用中") == ""
assert (PDF / "FastPdf.exe").read_bytes() == program and running.poll() is None
running.kill()
running.wait()
expect(0, "install", releases, "FastPdf")
assert (PDF / "FastPdf.exe").read_text() == "eleven"

# Older, and changed on the way.
release("FastPdf", "1.9.0", {"FastPdf.exe": "nine"})
expect(1, "install", releases, "FastPdf", says="較舊")
release("FastPdf", "1.12.0", {"FastPdf.exe": "twelve"})
archive = next(releases.glob("*.zip"))
archive.write_bytes(archive.read_bytes().replace(b"FastPdf", b"FastPdg"))
expect(1, "install", releases, "FastPdf", says="不符")
assert (PDF / "FastPdf.exe").read_text() == "eleven"

# FastSetup replaces itself while it is running, and the installed one goes on working.
own = programs / "FastSetup" / "FastSetup.exe"
for version in ("1.0.0", "1.0.1"):
    release("FastSetup", version, {"FastSetup.exe": setup.read_bytes()})
    expect(0, "install", releases, "FastSetup")
    assert own.read_bytes() == setup.read_bytes()
expect(0, "list", releases, program=own)

# The raised part does not follow what a user could have prepared.
handed = work / "handed"


def hand_over(folder, expected=0x8007000D):
    code, _ = run("raised-install", folder, "FastPdf")
    assert code == expected and "已安裝" not in report.read_text("utf-8")
    assert (PDF / "FastPdf.exe").read_text() == "eleven"


release("FastPdf", "1.13.0", {"FastPdf.exe": "thirteen"})
real = work / "real"
real.mkdir()
for end in ("fastsig", "zip"):
    shutil.copy(next(releases.glob(f"*.{end}")), real / f"FastPdf.{end}")
handed.mkdir()
for end in ("fastsig", "zip"):
    os.symlink(real / f"FastPdf.{end}", handed / f"FastPdf.{end}")
hand_over(handed)
subprocess.run(["cmd", "/c", "mklink", "/J", work / "junction", real], check=True, stdout=subprocess.DEVNULL)
hand_over(work / "junction")
for folder in (r"\\localhost\c$\Windows", r"\\?\C:\Windows", r"\\.\pipe", "relative",
               str(real) + r"\..\real", str(real).replace("\\", "/")):
    hand_over(folder)
# "C:" names a file in the root of the drive, which is not there.
hand_over("C:", 0x80070002)
# It writes no log: the folder belongs to the user.
unlogged(2, "raised-install", real, "..\\FastPdf")
unlogged(2, "raised-install", real)
# The same folder without any trick is taken, so it was the tricks that were refused.
unlogged(0, "raised-install", real, "FastPdf")
assert (PDF / "FastPdf.exe").read_text() == "thirteen"

# While another run is at work, nothing is done, and its report is not taken for this one.
lock = programs / "_lock"
assert sorted(rule.split("|")[0] for rule in acl(lock)["rules"]) == ["BUILTIN\\Administrators", "NT AUTHORITY\\SYSTEM"]
with open(lock / "lock", "rb"):
    failed = noted(1, "remove", "FastPdf", says="沒有回報結果（代碼 0x00000002）")
    # A report of another run stays as it is and is not shown, because code 2 promises none. That the number has to be
    # the right one is held to a test of raised.rs.
    stale = "1\nFastPdf　已安裝\n".encode()
    report.write_bytes(stale)
    code, text = run("remove", "FastPdf")
    assert code == 1 and "沒有回報結果" in text and "已安裝" not in text
    assert report.read_bytes() == stale
    unlogged(2, "raised-remove", "FastPdf")
assert failed.count("\n") == 1 and "stage=Raised at=setup/user.rs:" in failed and "code=0x00000002" in failed
assert PDF.exists()

# What is damaged is told and noted.
state = programs / "_state" / "FastPdf.fastsig"
good = state.read_bytes()
state.write_bytes(b"damaged")
listed = noted(0, "list", releases, says="版本紀錄損壞")
assert listed.count("\n") == 1 and "stage=Setup at=setup/user.rs:" in listed and "StateDamaged" in listed
# Noted also when the missing archive is what is shown.
archive = next(releases.glob("*.zip"))
archive.rename(work / "aside.zip")
listed = noted(0, "list", releases, says="缺少壓縮檔")
assert listed.count("\n") == 1 and "StateDamaged" in listed
(work / "aside.zip").rename(archive)
failed = noted(1, "install", releases, "FastPdf", says="版本紀錄損壞")
assert failed.count("\n") == 1 and "stage=Raised at=setup/user.rs:" in failed and "code=0x8007000D" in failed
unlogged(0x8007000D, "raised-install", real, "FastPdf")
# Several programs give the highest code. There are no files of FastSetup here.
unlogged(0x80070002, "raised-install", real, "FastSetup")
for products in (("FastPdf", "FastSetup"), ("FastSetup", "FastPdf")):
    unlogged(0x8007000D, "raised-install", real, *products)
state.write_bytes(good)

# What would be refused is not signed in the first place.
for product, version, name in (("FastPdf", "1.08.0", "FastPdf.exe"), ("FastPdf", "1.14.0", "read me.txt"),
                               ("FastPdf", "1.14.0", ".keep"), ("FastSetup", "1.14.0", "other.exe"),
                               ("Other", "1.14.0", "Other.exe")):
    try:
        release(product, version, {name: "x"})
    except (subprocess.CalledProcessError, OSError):
        continue
    raise AssertionError(f"signed {product} {version} {name}")

# The private folder is private from the start: stop a run in the middle by a missing archive and look.
(real / "FastPdf.zip").unlink()
code, _ = run("raised-install", real, "FastPdf")
assert code == 0x80070002
about = acl(programs / "_incoming")
print(about)
assert about["closed"] and about["owner"] == "BUILTIN\\Administrators"
assert sorted(rule.split("|")[0] for rule in about["rules"]) == ["BUILTIN\\Administrators", "NT AUTHORITY\\SYSTEM"]

expect(0, "remove", "FastPdf", says="已移除")
assert not PDF.exists() and not (programs / "_incoming").exists()
expect(1, "remove", "FastSetup")
release("FastPdf", "1.12.0", {"FastPdf.exe": "twelve"})
expect(1, "install", releases, "FastPdf", says="較舊")
print("everything as expected")
