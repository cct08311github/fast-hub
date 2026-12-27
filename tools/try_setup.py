"""Installs, updates and removes for real on Windows, and tries what must not work.

  try_setup.py <FastSetup.exe made for the test key> <private test key> <work folder>

Must run raised, on a computer that may be thrown away: it writes to Program Files\\Fast.
"""
import contextlib
import ctypes
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import winreg

setup, key, work = (pathlib.Path(p).resolve() for p in sys.argv[1:4])
programs = pathlib.Path(os.environ["ProgramFiles"]) / "Fast"
releases = work / "releases"
here = pathlib.Path(__file__).parent
PDF = programs / "FastPdf"
state_folder = programs / "_state"


def release(product, version, files):
    """Signs a release, which is then the only one in `releases`."""
    source = work / "source"
    shutil.rmtree(source, ignore_errors=True)
    for name, content in files.items():
        path = source / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content if isinstance(content, bytes) else content.encode())
    shutil.rmtree(releases, ignore_errors=True)
    subprocess.run([sys.executable, here / "make_release.py", "--test", product, version, source, releases, "--",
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


def quoted(path):
    """Between single quotes for PowerShell, where a quote in it is written twice."""
    return "'" + str(path).replace("'", "''") + "'"


def updates(expected):
    """What FastHub reads: exactly one line of JSON on the standard output."""
    done = subprocess.run([setup, "updates"], capture_output=True, timeout=120)
    text = done.stdout.decode("utf-8")
    print(f"> updates: {done.returncode}\n{text}{done.stderr.decode('utf-8', 'replace')}", flush=True)
    assert done.returncode == 0 and text.endswith("\n") and text.count("\n") == 1 and json.loads(text) == expected, expected


def run_unread(*arguments):
    """Runs with nobody to read what it says: the reading end of the pipe is closed before the program starts."""
    read, write = os.pipe()
    os.close(read)
    try:
        done = subprocess.run([setup, *arguments], stdout=write, stderr=write, timeout=120)
    finally:
        os.close(write)
    print(f"> {' '.join(map(str, arguments))}, unread: {done.returncode}", flush=True)
    assert done.returncode == 0, done.returncode


def update_of_pdf(old, new):
    return {"format": 1, "updates": [{"product": "FastPdf", "from": old, "to": new}]}


NOTHING_NEWER = {"format": 1, "updates": []}
# Where FastSetup remembers the folder with the releases.
setting = pathlib.Path(os.environ["LOCALAPPDATA"]) / "FastSetup" / "folder.txt"


def report():
    """The one report there is: each run has its own and deletes the earlier ones."""
    found = list(state_folder.glob("report*.txt"))
    assert len(found) == 1 and re.fullmatch(r"report-[1-9][0-9]*\.txt", found[0].name), found
    return found[0].read_text("utf-8")


@contextlib.contextmanager
def held(path):
    """Open without sharing, as any user who may read the file can do."""
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateFileW.restype = ctypes.c_void_p
    kernel.CreateFileW.argtypes = [ctypes.c_wchar_p, ctypes.c_uint32, ctypes.c_uint32, ctypes.c_void_p,
                                   ctypes.c_uint32, ctypes.c_uint32, ctypes.c_void_p]
    kernel.CloseHandle.argtypes = [ctypes.c_void_p]
    # To read, shared with nobody, only an existing file.
    handle = kernel.CreateFileW(str(path), 0x8000_0000, 0, None, 3, 0x80, None)
    if handle == ctypes.c_void_p(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        yield
    finally:
        kernel.CloseHandle(handle)


def acl(path):
    return json.loads(powershell(
        f"$a = Get-Acl -LiteralPath {quoted(path)}; @{{owner=$a.Owner; closed=$a.AreAccessRulesProtected; "
        "rules=@($a.Access | % { $_.IdentityReference.Value + '|' + $_.FileSystemRights })} | ConvertTo-Json -Depth 4"))


assert not programs.exists(), f"{programs} is there already"
assert not setting.exists(), f"{setting} is there already"
updates({"format": 1, "problem": "no-folder"})

# Install, and see who owns the result and who may change it.
release("FastPdf", "1.9.0", {"FastPdf.exe": "nine", "ocr/data.bin": b"\0" * 300_000})
expect(0, "list", releases, says="FastPdf 1.9.0")
code, text = run("install", releases, "FastPdf")
assert code == 0 and "已安裝" in text
# What the raised part wrote is what the user sees.
assert report().strip() in text.replace("\r\n", "\n")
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
# The first installation remembers its folder, and one from elsewhere does not change that.
assert pathlib.Path(setting.read_text("utf-8")) == releases
updates(NOTHING_NEWER)
# Output that nobody reads ends nothing and changes no exit code.
run_unread("updates")
run_unread("list", releases)
shutil.copytree(releases, work / "elsewhere")
expect(0, "install", work / "elsewhere", "FastPdf", says="已安裝")
assert pathlib.Path(setting.read_text("utf-8")) == releases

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
updates(update_of_pdf("1.9.0", "1.10.0"))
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
    assert code == expected and "已安裝" not in report()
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
    # Reports of other runs stay as they are and are not shown. 4 is the process of Windows itself, so that no run
    # of FastSetup has it.
    stale = "FastPdf　已安裝\n".encode()
    others = [state_folder / "report.txt", state_folder / "report-4.txt"]
    for other in others:
        other.write_bytes(stale)
    code, text = run("remove", "FastPdf")
    assert code == 1 and "沒有回報結果" in text and "已安裝" not in text
    assert all(other.read_bytes() == stale for other in others)
    unlogged(2, "raised-remove", "FastPdf")
assert failed.count("\n") == 1 and "stage=Raised at=setup/user.rs:" in failed and "code=0x00000002" in failed
assert PDF.exists()

# Whoever holds an earlier report open holds up nothing.
release("FastPdf", "1.14.0", {"FastPdf.exe": "fourteen"})
others = [state_folder / "report.txt", state_folder / "report-4.txt"]
for other in others:
    other.write_text("an earlier result\n", "utf-8")
with held(others[0]), held(others[1]):
    code, text = run("install", releases, "FastPdf")
    assert code == 0 and "已安裝" in text and "an earlier result" not in text
    assert all(other.exists() for other in others)
assert (PDF / "FastPdf.exe").read_text() == "fourteen"
# Let go, the next run clears them away.
expect(0, "install", releases, "FastPdf", says="已安裝")
assert not any(other.exists() for other in others)
report()

# A note that cannot be read is not a damaged one.
release("FastPdf", "1.15.0", {"FastPdf.exe": "fifteen"})
with held(state_folder / "FastPdf.fastsig"):
    code, text = run("install", releases, "FastPdf")
    assert code == 1 and "讀寫檔案失敗" in text and "損壞" not in text
assert (PDF / "FastPdf.exe").read_text() == "fourteen"

# What is damaged is told and noted.
state = programs / "_state" / "FastPdf.fastsig"
good = state.read_bytes()
state.write_bytes(b"damaged")
listed = noted(0, "list", releases, says="版本紀錄損壞")
assert listed.count("\n") == 1 and "stage=Setup at=setup/user.rs:" in listed and "StateDamaged" in listed
# Without the archive too, what is refused is what is said.
archive = next(releases.glob("*.zip"))
archive.rename(work / "aside.zip")
listed = noted(0, "list", releases, says="版本紀錄損壞")
assert listed.count("\n") == 1 and "StateDamaged" in listed
state.write_bytes(good)
expect(0, "list", releases, says="缺少壓縮檔")
state.write_bytes(b"damaged")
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

# With FastHub go the shortcut in the start menu and the start at sign-in of the user who removes it, but only those
# that lead to the installed program.
# Read and written through .NET: a new profile may not have the key yet, which the cmdlets take for an error.
RUN_PATH = r"Software\Microsoft\Windows\CurrentVersion\Run"
RUN_KEY = "HKEY_CURRENT_USER\\" + RUN_PATH
link = pathlib.Path(powershell("[Environment]::GetFolderPath('Programs')")) / "FastHub.lnk"


def left():
    """Whether the shortcut is there, and what starts at sign-in."""
    return link.exists(), powershell(f"[Microsoft.Win32.Registry]::GetValue('{RUN_KEY}', 'FastHub', $null)")


assert left() == (False, ""), f"there is a FastHub of this user already: {left()}"
try:
    release("FastHub", "1.0.0", {"FastHub.exe": "hub"})
    installed = programs / "FastHub" / "FastHub.exe"
    elsewhere = pathlib.Path(os.environ["SystemRoot"], "System32", "cmd.exe")
    # Where the shortcut leads and what starts at sign-in, each apart from the other.
    for linked, started in ((installed, installed), (elsewhere, elsewhere), (installed, elsewhere),
                            (elsewhere, installed)):
        expect(0, "install", releases, "FastHub", says="已安裝")
        powershell(f"$s = (New-Object -ComObject WScript.Shell).CreateShortcut({quoted(link)}); "
                   f"$s.TargetPath = {quoted(linked)}; $s.Save(); $q = [char]34; "
                   f"[Microsoft.Win32.Registry]::SetValue('{RUN_KEY}', 'FastHub', "
                   f"$q + {quoted(started)} + $q + ' --background')")
        command = f'"{started}" --background'
        assert left() == (True, command), left()
        expect(0, "remove", "FastHub", says="已移除")
        assert not installed.exists()
        # Only what led to the removed program is gone.
        assert left() == (linked != installed, command if started != installed else ""), left()
finally:
    # Nothing of this was there before, so all of it is of this part.
    try:
        link.unlink(missing_ok=True)
    finally:
        powershell(f"$k = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('{RUN_PATH}', $true); "
                   "if ($k) { $k.DeleteValue('FastHub', $false); $k.Close() }")

release("FastPdf", "1.12.0", {"FastPdf.exe": "twelve"})
expect(1, "install", releases, "FastPdf", says="較舊")


def end_processes_of(path):
    """Ends what runs from exactly this file."""
    powershell(f"Get-Process | Where-Object {{ $_.Path -eq {quoted(path)} }} | "
               "Stop-Process -Force -ErrorAction SilentlyContinue")


def clean_up_after_window():
    """For when the script of the window did not end well: it was ended from outside, or failed, so that it may not have
    done this itself. Trouble here is only printed: the error of the script stays the one that is seen."""
    for step in (lambda: end_processes_of(setup), lambda: end_processes_of(PDF / "FastPdf.exe"),
                 lambda: PDF.exists() and subprocess.run([setup, "remove", "FastPdf"], check=True, timeout=60)):
        try:
            step()
        except (OSError, subprocess.SubprocessError) as error:
            print(f"could not clean up: {error}", flush=True)


# The window, used as a screen reader would use it. The folder is remembered beforehand; the program of the first
# release is one that can be left running.
release("FastPdf", "1.17.0", {"FastPdf.exe": "seventeen"})
newer = work / "newer"
releases.rename(newer)
release("FastPdf", "1.16.0", {"FastPdf.exe": program})
# The script puts back what it changes. So does this, for when the script is ended from outside.
THEMES = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
LIGHT = "AppsUseLightTheme"


def light_theme():
    """The value and its kind, or None when there is none."""
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, THEMES) as themes:
            return winreg.QueryValueEx(themes, LIGHT)
    except FileNotFoundError:
        return None


def put_back_theme(before):
    if before is None:
        # There may be neither the key nor the value.
        with contextlib.suppress(FileNotFoundError):
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, THEMES, 0, winreg.KEY_SET_VALUE) as themes:
                winreg.DeleteValue(themes, LIGHT)
    else:
        with winreg.CreateKey(winreg.HKEY_CURRENT_USER, THEMES) as themes:
            winreg.SetValueEx(themes, LIGHT, 0, before[1], before[0])


def put_back_setting(before):
    if before is None:
        setting.unlink(missing_ok=True)
    else:
        setting.write_bytes(before)


light_before = light_theme()
setting_before = setting.read_bytes() if setting.exists() else None
# So that what is removed after a failure can only be what the window test installed.
assert not PDF.exists()
try:
    setting.write_bytes(str(releases).encode())
    sys.stdout.flush()
    try:
        # The script gives itself 150 s. At worst it then still ends its programs (10 s each), removes what it
        # installed (60 s) and shows the windows and a picture of them.
        subprocess.run(["pwsh", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", here / "try_window.ps1",
                        "-Setup", setup, "-Releases", releases, "-Newer", newer, "-Shots", work / "shots"],
                       check=True, timeout=330)
    except (subprocess.TimeoutExpired, subprocess.CalledProcessError):
        # The script was ended, or ended with an error. What runs from the file under test, or from what was installed
        # here, was started by this run.
        clean_up_after_window()
        raise
finally:
    try:
        put_back_theme(light_before)
    finally:
        put_back_setting(setting_before)
assert not PDF.exists()
print("everything as expected")
