# Uses the window of FastSetup through UI Automation, as a screen reader would, and with keys, as a user would. Called
# by try_setup.py, which made the releases and remembered -Releases as the folder. -Newer holds the next version of
# FastPdf; the one in -Releases is a copy of cmd.exe, so that it can be left running. The two test folders trade
# places during the update. Use only on the disposable desktop prepared by try_setup.py. For PowerShell 7 (pwsh).
# The byte order mark of this file is for Windows PowerShell, which would misread the Chinese sentences without it.
param(
    [Parameter(Mandatory)] [string] $Setup,
    [Parameter(Mandatory)] [string] $Releases,
    [Parameter(Mandatory)] [string] $Newer,
    [Parameter(Mandatory)] [string] $Shots
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

# The caller prepares two sibling folders with one release each. Do not follow a redirected folder or file.
function Full-Path([string] $path) {
    $full = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($path)
    [System.IO.Path]::TrimEndingDirectorySeparator([System.IO.Path]::GetFullPath($full))
}
function Assert-PlainPath([string] $path) {
    while ($path) {
        if ([System.IO.File]::GetAttributes($path) -band [System.IO.FileAttributes]::ReparsePoint) {
            throw "unexpected reparse point: $path"
        }
        $path = [System.IO.Path]::GetDirectoryName($path)
    }
}
function Assert-TrialRelease([string] $folder, [string] $version) {
    if ([System.IO.Path]::GetDirectoryName($folder) -ne $work -or
        -not (Test-Path -LiteralPath $folder -PathType Container)) {
        throw "expected a folder directly under $work for version $version"
    }
    Assert-PlainPath $folder
    $items = @(Get-ChildItem -LiteralPath $folder -Force)
    $names = "FastPdf-$version.zip", "FastPdf-$version.fastsig"
    if ($items.Count -ne 2) { throw "expected only a FastPdf $version release in $folder" }
    foreach ($item in $items) {
        if ($item.PSIsContainer -or $item.Name -cnotin $names) { throw "unexpected entry in $folder" }
        Assert-PlainPath $item.FullName
    }
}
$shotsPath = Full-Path $Shots
$work = [System.IO.Path]::GetDirectoryName($shotsPath)
$releasesPath = Full-Path $Releases
$newerPath = Full-Path $Newer
if (-not $work -or $work -eq [System.IO.Path]::GetPathRoot($work) -or $releasesPath -eq $newerPath) {
    throw 'expected distinct test folders in a dedicated work folder'
}
Assert-TrialRelease $releasesPath '1.16.0'
Assert-TrialRelease $newerPath '1.17.0'
$aside = Join-Path $work 'releases.before-update'
if ($shotsPath -eq $aside -or (Test-Path -LiteralPath $shotsPath) -or (Test-Path -LiteralPath $aside)) {
    throw 'the screenshot and backup folders must be new and separate'
}

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing, System.Windows.Forms, System.IO.Compression.FileSystem

# At its first use UI Automation loads what knows the controls of Win32, after asking the stack who calls. A method of
# a script has no type to ask for, which ends in a NullReferenceException and leaves every control a Pane
# (LoadDefaultProxies in ProxyManager.cs). So the first use comes through reflection, whose caller is .NET itself. The
# empty table adds nothing of its own.
try {
    $register = [System.Windows.Automation.ClientSettings].GetMethod('RegisterClientSideProviders')
    $nothing = [System.Windows.Automation.ClientSideProviderDescription[]]::new(0)
    [void]$register.Invoke($null, [object[]] @(, $nothing))
    Write-Host 'UI Automation has loaded what knows the controls of Win32'
}
catch { Write-Host "UI Automation cannot load what knows the controls of Win32: $($_.Exception)" }

Add-Type -Namespace FastTry -Name Native -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr w, uint message, IntPtr wparam, IntPtr lparam);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr w);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, IntPtr extra);
[StructLayout(LayoutKind.Sequential)] public struct RECT {
    public int Left; public int Top; public int Right; public int Bottom;
}
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr w, out RECT area);
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr w, IntPtr dc, uint flags);
'@
# So that the screenshots are of the whole window at any scaling.
[void][FastTry.Native]::SetProcessDPIAware()

$Element = [System.Windows.Automation.AutomationElement]
$Children = [System.Windows.Automation.TreeScope]::Children
$Descendants = [System.Windows.Automation.TreeScope]::Descendants
$Every = [System.Windows.Automation.Condition]::TrueCondition

# The control identifiers in window.rs.
$ListId = 100
$AgainId = 102
$RemoveId = 103
$CloseId = 105
$MainId = 106

$programs = Join-Path $env:ProgramFiles 'Fast'
$pdf = Join-Path $programs 'FastPdf\FastPdf.exe'
$pdfFolder = [System.IO.Path]::GetDirectoryName($pdf)
$setting = Join-Path $env:LOCALAPPDATA 'FastSetup\folder.txt'
$themes = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'

# Only what this script started is closed by it.
$started = New-Object System.Collections.ArrayList
$script:process = $null
$script:window = $null

# The whole run ends itself before try_setup.py would, so that what was changed can still be put back.
$MostSeconds = 150

function Wait-For([string] $what, [scriptblock] $check, [int] $seconds = 20) {
    $until = [DateTime]::UtcNow.AddSeconds($seconds)
    $trouble = ''
    while ([DateTime]::UtcNow -lt $until) {
        if ($clock.Elapsed.TotalSeconds -ge $MostSeconds) {
            throw "the run has taken $MostSeconds s, while waiting for $what. $trouble"
        }
        try {
            $found = & $check
            if ($found) { return $found }
        }
        catch { $trouble = "$_" }
        Start-Sleep -Milliseconds 100
    }
    throw "waited $seconds s in vain for $what. $trouble"
}

function By-Id($id) {
    $condition = New-Object System.Windows.Automation.PropertyCondition($Element::AutomationIdProperty, "$id")
    $found = $script:window.FindFirst($Children, $condition)
    if (-not $found) { throw "no control with the automation id $id" }
    $found
}

# Everything that the sentences and buttons of the window say, without the list.
function Window-Text {
    @($script:window.FindAll($Children, $Every) | ForEach-Object { $_.Current.Name }) -join "`n"
}

# The rows of the list, each with all that UI Automation tells about it: name, description and state.
function Get-Rows {
    $list = By-Id $ListId
    $grid = $null
    [void]$list.TryGetCurrentPattern([System.Windows.Automation.GridPattern]::Pattern, [ref] $grid)
    $types = [System.Windows.Automation.ControlType]::ListItem, [System.Windows.Automation.ControlType]::DataItem
    $at = 0
    foreach ($item in $list.FindAll($Children, $Every)) {
        if ($types -notcontains $item.Current.ControlType) { continue }
        $parts = @($item.Current.Name)
        $parts += @($item.FindAll($Descendants, $Every) | ForEach-Object { $_.Current.Name })
        if ($grid) {
            foreach ($column in 1, 2) {
                # One way to the text may be missing where the other works, so a failure here is no failure yet.
                try { $parts += $grid.GetItem($at, $column).Current.Name } catch {}
            }
        }
        [pscustomobject]@{ Item = $item; Text = (@($parts | Where-Object { $_ }) -join ' | ') }
        $at++
    }
}

function Get-Row([string] $name) {
    Get-Rows | Where-Object { $_.Text.Contains($name) } | Select-Object -First 1
}

# The row once it is there: the list is filled anew at times.
function Find-Row([string] $name) {
    Wait-For "the row of $name" { Get-Row $name }
}

function Select-Row([string] $name) {
    (Find-Row $name).Item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
}

function Wait-Row([string] $name, [string] $state) {
    $found = Wait-For "the row of $name to say '$state'" {
        $row = Get-Row $name
        if ($row -and $row.Text.Contains($state)) { $row }
    }
    Write-Host "row: $($found.Text)"
}

function Wait-Sentence([string] $sentence, [int] $seconds = 20) {
    [void](Wait-For "the sentence '$sentence'" { (Window-Text).Contains($sentence) } $seconds)
    Write-Host "says: $sentence"
}

function Wait-Button($id, [string] $words) {
    Wait-For "the button $id to be usable and to say '$words'" {
        $button = By-Id $id
        if ($button.Current.IsEnabled -and (-not $words -or $button.Current.Name -eq $words)) { $button }
    }
}

function Press($id, [string] $words = '') {
    $button = Wait-Button $id $words
    Write-Host "press: $($button.Current.Name)"
    $invoke = $null
    if ($button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref] $invoke)) {
        $invoke.Invoke()
    }
    else {
        Write-Host 'no InvokePattern on this button, so it is sent BM_CLICK'
        [void][FastTry.Native]::PostMessageW([IntPtr] $button.Current.NativeWindowHandle, 0xF5, [IntPtr]::Zero, [IntPtr]::Zero)
    }
}

# Keys as from the keyboard, which only reach the window that is in front.
function Send-Keys([string] $keys) {
    $handle = [IntPtr] $script:window.Current.NativeWindowHandle
    [void](Wait-For 'the window to come to the front' {
            if ([FastTry.Native]::GetForegroundWindow() -eq $handle) { return $true }
            # Windows lets a program bring a window to the front only after it had a key itself: Alt, down and up.
            [FastTry.Native]::keybd_event(0x12, 0, 0, [IntPtr]::Zero)
            [FastTry.Native]::keybd_event(0x12, 0, 2, [IntPtr]::Zero)
            [void][FastTry.Native]::SetForegroundWindow($handle)
        })
    Write-Host "keys: '$keys'"
    [System.Windows.Forms.SendKeys]::SendWait($keys)
}

# The check box of a row, which is offered by the row itself or by a part of it.
function Get-Box($row, [string] $name) {
    foreach ($part in @($row.Item) + @($row.Item.FindAll($Descendants, $Every))) {
        $toggle = $null
        if ($part.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref] $toggle)) {
            return [pscustomobject]@{ Part = $part; Toggle = $toggle }
        }
    }
    $offered = @($row.Item.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName }) -join ', '
    throw "no TogglePattern on the row of $name; it offers: $offered"
}

# Asked by a method, because an error of a property is silently nothing in PowerShell.
function Get-Tick($box) {
    $box.Part.GetCurrentPropertyValue([System.Windows.Automation.TogglePattern]::ToggleStateProperty)
}

# Whether the box comes to be as wanted. It may take a moment, as the window sets it itself.
function Test-Tick([string] $name, $wanted) {
    # Nothing was asked of the box yet.
    if ($null -eq $wanted) { return $false }
    try {
        [void](Wait-For "the box of $name to be $wanted" {
                $row = Get-Row $name
                $row -and (Get-Tick (Get-Box $row $name)) -eq $wanted
            } 5)
        $true
    }
    catch { $false }
}

# Switches the box of a row once. The row may be made anew while it is used; then it is looked for again, and switched
# again only when the attempt before has not taken effect after all.
function Switch-Row([string] $name) {
    $wanted = $null
    foreach ($attempt in 1..3) {
        try {
            $box = Get-Box (Find-Row $name) $name
            if ($null -eq $wanted) {
                $on = [System.Windows.Automation.ToggleState]::On
                $wanted = if ((Get-Tick $box) -eq $on) { [System.Windows.Automation.ToggleState]::Off } else { $on }
            }
            # The window takes the wish and sets the box itself, which the caller of Toggle may not expect.
            $box.Toggle.Toggle()
            return
        }
        catch [System.Windows.Automation.ElementNotAvailableException] {
            if (Test-Tick $name $wanted) {
                Write-Host "the box of $name is switched, though its row went away: $_"
                return
            }
            if ($attempt -eq 3) { throw }
            Write-Host "the row of $name went away, so it is looked for again: $_"
        }
        catch {
            if (-not (Test-Tick $name $wanted)) { throw }
            Write-Host "the box of $name is switched, though Toggle said: $_"
            return
        }
    }
}

# FastSetup without arguments. Started through .NET, which keeps the handle, so that the exit code can be read
# afterwards; what Start-Process gives back may not have it.
function Start-Setup {
    $process = [System.Diagnostics.Process]::Start($Setup)
    [void]$started.Add($process)
    $process
}

function Start-Window {
    $script:process = Start-Setup
    $ofProcess = New-Object System.Windows.Automation.PropertyCondition($Element::ProcessIdProperty, $script:process.Id)
    $ofClass = New-Object System.Windows.Automation.PropertyCondition($Element::ClassNameProperty, 'FastSetup')
    $both = [System.Windows.Automation.AndCondition]::new($ofProcess, $ofClass)
    $script:window = Wait-For 'the window' { $Element::RootElement.FindFirst($Children, $both) }
    # Without the providers every control is a Pane, and waiting would not help. 101 is the first button.
    $button = (By-Id 101).Current.ControlType
    $list = (By-Id $ListId).Current.ControlType
    $types = [System.Windows.Automation.ControlType]::List, [System.Windows.Automation.ControlType]::DataGrid
    if ($button -ne [System.Windows.Automation.ControlType]::Button -or $types -notcontains $list) {
        throw ("UI Automation takes control 101 for $($button.ProgrammaticName), not a Button, or 100 for " +
            "$($list.ProgrammaticName), not a List or DataGrid.")
    }
    [void](Wait-For 'the list' { (By-Id $AgainId).Current.IsEnabled -and @(Get-Rows).Count -ge 2 })
}

function Close-Window {
    Press $CloseId
    [void](Wait-For 'the window to close' { $script:process.HasExited })
    Assert ($script:process.ExitCode -eq 0) "the window ends with 0, not $($script:process.ExitCode)"
}

# Draws our own window into a file, so that nothing that lies over it gets into the picture. Returns the average
# brightness of the picture, from 0 for black to 1 for white, or $null when there is no picture.
function Save-Screenshot([string] $name) {
    $picture = $null
    $drawing = $null
    try {
        $handle = [IntPtr] $script:window.Current.NativeWindowHandle
        $area = [FastTry.Native+RECT]::new()
        if (-not [FastTry.Native]::GetWindowRect($handle, [ref] $area)) { throw 'the size of the window is not told' }
        Start-Sleep -Milliseconds 500
        $picture = New-Object System.Drawing.Bitmap(($area.Right - $area.Left), ($area.Bottom - $area.Top))
        $drawing = [System.Drawing.Graphics]::FromImage($picture)
        $dc = $drawing.GetHdc()
        try {
            # 2 is PW_RENDERFULLCONTENT: also what is drawn without the old kind of painting.
            if (-not [FastTry.Native]::PrintWindow($handle, $dc, 2)) { throw 'the window does not draw itself' }
        }
        finally { $drawing.ReleaseHdc($dc) }
        # Every eighth pixel each way is enough to tell light from dark.
        $sum = 0.0
        $count = 0
        for ($y = 0; $y -lt $picture.Height; $y += 8) {
            for ($x = 0; $x -lt $picture.Width; $x += 8) {
                $pixel = $picture.GetPixel($x, $y)
                $sum += (0.299 * $pixel.R + 0.587 * $pixel.G + 0.114 * $pixel.B) / 255
                $count++
            }
        }
        $brightness = $sum / $count
        $file = Join-Path $shotsPath "$name.png"
        Assert-PlainPath $shotsPath
        $output = [System.IO.File]::Open($file, [System.IO.FileMode]::CreateNew)
        try {
            $picture.Save($output, [System.Drawing.Imaging.ImageFormat]::Png)
            $output.Position = 0
            $reader = [System.IO.BinaryReader]::new($output)
            try { $text = [Convert]::ToBase64String($reader.ReadBytes($output.Length)) }
            finally { $reader.Dispose() }
        }
        finally { $output.Dispose() }
    }
    catch {
        Write-Host "no screenshot '$name': $_"
        return $null
    }
    finally {
        if ($drawing) { $drawing.Dispose() }
        if ($picture) { $picture.Dispose() }
    }
    Write-Host ("screenshot '{0}' has the brightness {1:N2}" -f $name, $brightness)
    # Also into the log, for whoever can read that but not download the files.
    Write-Host "::group::screenshot $name"
    Write-Host "picture $name"
    for ($at = 0; $at -lt $text.Length; $at += 4000) {
        Write-Host $text.Substring($at, [Math]::Min(4000, $text.Length - $at))
    }
    Write-Host 'end of picture'
    Write-Host '::endgroup::'
    $brightness
}

# All that the windows of the running FastSetup show, to be read in the log of a failed run.
function Show-Windows {
    if (-not $script:process -or $script:process.HasExited) {
        if ($script:process) { Write-Host "FastSetup has ended with code $($script:process.ExitCode)." }
        return
    }
    $ofProcess = New-Object System.Windows.Automation.PropertyCondition($Element::ProcessIdProperty, $script:process.Id)
    foreach ($top in $Element::RootElement.FindAll($Children, $ofProcess)) {
        Write-Host "window '$($top.Current.Name)' of class $($top.Current.ClassName)"
        foreach ($part in $top.FindAll($Descendants, $Every)) {
            $about = $part.Current
            $type = $about.ControlType.ProgrammaticName -replace '^ControlType\.'
            $patterns = @($part.GetSupportedPatterns() | ForEach-Object {
                    $_.ProgrammaticName -replace 'PatternIdentifiers\.Pattern$' }) -join ','
            Write-Host "  $type id=$($about.AutomationId) enabled=$($about.IsEnabled) [$patterns] $($about.Name)"
        }
    }
}

function Assert([bool] $holds, [string] $what) {
    if (-not $holds) { throw "expected: $what" }
}

# try_setup.py writes exactly this path before starting us. Never replace another setting.
function Assert-TrialSetting {
    Assert-PlainPath $setting
    if ([System.Text.Encoding]::UTF8.GetString([System.IO.File]::ReadAllBytes($setting)) -cne $Releases -or
        (Test-Path -LiteralPath ([System.IO.Path]::ChangeExtension($setting, 'new')))) {
        throw 'the remembered folder does not belong to this run or a save is pending'
    }
}

function Restore-Folder {
    if (-not $forgotten) { return }
    try {
        if (Test-Path -LiteralPath $setting) { Assert-TrialSetting; return }
        Assert-PlainPath ([System.IO.Path]::GetDirectoryName($setting))
        $file = [System.IO.File]::Open($setting, [System.IO.FileMode]::CreateNew)
        try { $file.Write($folderBefore, 0, $folderBefore.Length) }
        finally { $file.Dispose() }
    }
    catch { Write-Host "the remembered folder cannot be put back: $_"; $script:code = 1 }
}

function Assert-TrialInstallation {
    Assert-PlainPath $pdf
    if (@(Get-ChildItem -LiteralPath $pdfFolder -Force).Count -ne 1 -or
        (Get-FileHash -LiteralPath $pdf).Hash -notin @($cmd.Hash, $newerHash)) {
        throw 'the installed folder no longer matches this window test'
    }
}

function Set-Theme($light) {
    Set-ItemProperty -LiteralPath $themes -Name AppsUseLightTheme -Value $light -Type DWord
}

$clock = [System.Diagnostics.Stopwatch]::StartNew()
Assert-PlainPath $programs
if (Test-Path -LiteralPath $pdfFolder) { throw "already present: $pdfFolder" }
Assert-TrialSetting
$folderBefore = [System.Text.Encoding]::UTF8.GetBytes($Releases)
$cmd = Get-FileHash -LiteralPath (Join-Path $env:SystemRoot 'System32\cmd.exe')
[void](New-Item -ItemType Directory -Path $shotsPath)
# Opens the key where it is there already, and changes nothing in it then.
[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($themes.Substring('HKCU:\'.Length)).Dispose()
$lightBefore = (Get-ItemProperty -LiteralPath $themes).AppsUseLightTheme
$forgotten = $false
$savedOriginal = $false
$movedNewer = $false
$newerHash = $null
$isInstalledHere = $false
$blocker = $null
$code = 0
$hasFailed = $false
try {
    Set-Theme 1
    Start-Window
    Wait-Row 'FastSetup' '已安裝 1.0.1'
    Wait-Row 'FastPdf' '可安裝 1.16.0'

    # A second start ends by itself, and there is still one window.
    $second = Start-Setup
    Assert ($second.WaitForExit(15000)) 'the second start has ended by itself'
    Assert ($second.ExitCode -eq 0) "the second start ends with 0, not $($second.ExitCode)"
    $ofClass = New-Object System.Windows.Automation.PropertyCondition($Element::ClassNameProperty, 'FastSetup')
    $count = $Element::RootElement.FindAll($Children, $ofClass).Count
    Assert ($count -eq 1) "one window of FastSetup, not $count"
    Write-Host 'a second start left one window'

    # FastSetup is installed already, so a new program is not chosen by itself.
    Switch-Row 'FastPdf'
    [void](Wait-Button $MainId '安裝 1 項')
    $lightShot = Save-Screenshot 'light'

    # Forgotten here, to see that the installation remembers the folder again.
    if (Test-Path -LiteralPath $pdfFolder) { throw "already present: $pdfFolder" }
    Assert-TrialSetting
    [System.IO.File]::Delete($setting)
    $forgotten = $true
    Press $MainId '安裝 1 項'
    Wait-Sentence '已安裝 FastPdf。' 30
    Assert ((Get-FileHash -LiteralPath $pdf).Hash -eq $cmd.Hash) "$pdf is the released file"
    $isInstalledHere = $true
    Assert ([System.IO.File]::ReadAllText($setting) -eq $Releases) "$setting names $Releases"
    Wait-Row 'FastPdf' '已是最新 1.16.0'
    [void](Save-Screenshot 'installed')

    # A program that runs is not replaced.
    $blocker = Start-Process -FilePath $pdf -ArgumentList '/d', '/k' -WindowStyle Hidden -PassThru
    [void]$started.Add($blocker)
    # Rename only the two checked test folders. Each move fails if its destination is already taken.
    Assert-TrialRelease $releasesPath '1.16.0'
    Assert-TrialRelease $newerPath '1.17.0'
    $zip = Join-Path $newerPath 'FastPdf-1.17.0.zip'
    $archive = [System.IO.Compression.ZipFile]::OpenRead($zip)
    try {
        $stream = $archive.GetEntry('FastPdf.exe').Open()
        try { $newerHash = (Get-FileHash -InputStream $stream).Hash }
        finally { $stream.Dispose() }
    }
    finally { $archive.Dispose() }
    Assert ($newerHash -ne $cmd.Hash) 'the two versions differ'
    [System.IO.Directory]::Move($releasesPath, $aside)
    $savedOriginal = $true
    [System.IO.Directory]::Move($newerPath, $releasesPath)
    $movedNewer = $true
    Press $AgainId
    Wait-Row 'FastPdf' '1.16.0 → 1.17.0'
    Press $MainId '安裝 1 項'
    Wait-Sentence '請先存檔並關閉 FastPdf，再試一次。'
    Wait-Row 'FastPdf' '執行中，請先關閉'
    Assert ((Get-FileHash -LiteralPath $pdf).Hash -eq $cmd.Hash) "$pdf is unchanged while it runs"
    [void](Save-Screenshot 'running')
    $blocker.Kill()
    Assert ($blocker.WaitForExit(10000)) 'the program that was run has ended'

    # F5 looks again, which shows when the release is put aside and back.
    $signed = Join-Path $releasesPath 'FastPdf-1.17.0.fastsig'
    [System.IO.File]::Move($signed, "$signed.aside")
    try {
        Send-Keys '{F5}'
        Wait-Row 'FastPdf' '已安裝 1.16.0'
    }
    finally { [System.IO.File]::Move("$signed.aside", $signed) }
    Send-Keys '{F5}'
    Wait-Row 'FastPdf' '1.16.0 → 1.17.0'

    # Space changes the box of the row that has the keyboard: the second row is FastPdf.
    [void](Wait-Button $MainId '安裝 1 項')
    (By-Id $ListId).SetFocus()
    Send-Keys '{HOME}{DOWN}'
    Send-Keys ' '
    [void](Wait-For 'Space to take the tick away' { (By-Id $MainId).Current.Name -eq '安裝' })
    Send-Keys ' '
    [void](Wait-Button $MainId '安裝 1 項')

    # Now that it is closed, the newer version replaces it.
    Assert-TrialInstallation
    Press $MainId '安裝 1 項'
    Wait-Sentence '已安裝 FastPdf。' 30
    Assert ((Get-FileHash -LiteralPath $pdf).Hash -eq $newerHash) "$pdf is the newer released file"
    Wait-Row 'FastPdf' '已是最新 1.17.0'

    # Esc takes the question about a removal back.
    Select-Row 'FastPdf'
    Press $RemoveId
    Wait-Sentence '要移除 FastPdf 嗎？'
    [void](Wait-Button $MainId '移除 FastPdf')
    Send-Keys '{ESC}'
    [void](Wait-For 'Esc to take the question back' {
            -not (Window-Text).Contains('要移除 FastPdf 嗎？') -and (By-Id $MainId).Current.Name -ne '移除 FastPdf'
        })
    Start-Sleep -Milliseconds 500
    Assert (Test-Path -LiteralPath $pdf) "$pdf is still there after Esc"

    # Removal needs a second press.
    Press $RemoveId
    Wait-Sentence '要移除 FastPdf 嗎？'
    [void](Wait-Button $MainId '移除 FastPdf')
    Start-Sleep -Milliseconds 500
    Assert (Test-Path -LiteralPath $pdf) "$pdf is still there before the second press"
    [void](Save-Screenshot 'asking-to-remove')
    Assert-TrialInstallation
    Press $MainId '移除 FastPdf'
    Wait-Sentence '已移除 FastPdf。' 30
    Assert (-not (Test-Path -LiteralPath $pdf)) "$pdf is gone"
    $isInstalledHere = $false
    Close-Window

    Set-Theme 0
    Start-Window
    $darkShot = Save-Screenshot 'dark'
    Close-Window
    # The backgrounds in draw.rs are about 0.92 to 0.99 bright in light colors and 0.12 to 0.16 in dark ones.
    Assert ($null -ne $lightShot -and $null -ne $darkShot) 'there are pictures of the light and the dark window'
    Assert ($lightShot -gt 0.7) "the light window is light, not $lightShot"
    Assert ($darkShot -lt 0.4) "the dark window is dark, not $darkShot"
    Write-Host ("the window did as expected, in {0:N0} s" -f $clock.Elapsed.TotalSeconds)
}
catch {
    Write-Host "FAILED: $_"
    Write-Host $_.ScriptStackTrace
    $hasFailed = $true
    $code = 1
}
finally {
    # What the user had set comes first, and each step on its own, so that one that fails holds up no other.
    try {
        if ($null -eq $lightBefore) {
            Remove-ItemProperty -LiteralPath $themes -Name AppsUseLightTheme -ErrorAction SilentlyContinue
        }
        else { Set-Theme $lightBefore }
    }
    catch { Write-Host "the theme cannot be put back: $_"; $code = 1 }
    Restore-Folder
    # Only now, so that nothing that hangs here keeps what the user had set from coming back.
    if ($hasFailed) {
        try { Show-Windows }
        catch { Write-Host "the windows cannot be listed: $_" }
        try { if ($script:window -and -not $script:process.HasExited) { [void](Save-Screenshot 'failure') } }
        catch { Write-Host "no picture of the window: $_" }
    }
    foreach ($own in $started) {
        try {
            if (-not $own.HasExited) {
                $own.Kill()
                [void]$own.WaitForExit(10000)
            }
        }
        catch { Write-Host "a program cannot be ended: $_"; $code = 1 }
    }
    # Left only after a failure: a run that went well has removed it.
    if ($isInstalledHere -and (Test-Path -LiteralPath $pdf)) {
        try {
            Assert-TrialInstallation
            $removal = [System.Diagnostics.Process]::Start($Setup, 'remove FastPdf')
            if (-not $removal.WaitForExit(60000)) { throw 'the removal does not end' }
            if (Test-Path -LiteralPath $pdf) { throw "$pdf is still there" }
        }
        catch { Write-Host "what was installed cannot be removed: $_"; $code = 1 }
    }
    # Reverse only moves that succeeded. Never merge or remove folders if another entry has appeared.
    try {
        if ($movedNewer) {
            Assert-TrialRelease $releasesPath '1.17.0'
            [System.IO.Directory]::Move($releasesPath, $newerPath)
        }
        if ($savedOriginal) {
            Assert-TrialRelease $aside '1.16.0'
            [System.IO.Directory]::Move($aside, $releasesPath)
        }
    }
    catch { Write-Host "the release folders cannot be put back: $_"; $code = 1 }
    # Once more: a FastSetup that still ran may have written it after the first time.
    Restore-Folder
}
exit $code
