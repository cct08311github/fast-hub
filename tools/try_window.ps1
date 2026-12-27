# Uses the window of FastSetup through UI Automation, as a screen reader would. Called by try_setup.py, which made the
# releases and remembered -Releases as the folder. -Newer holds the next version of FastPdf; the one in -Releases is a
# copy of cmd.exe, so that it can be left running. This file has a byte order mark: without it Windows PowerShell
# would misread the Chinese sentences.
param(
    [Parameter(Mandatory)] [string] $Setup,
    [Parameter(Mandatory)] [string] $Releases,
    [Parameter(Mandatory)] [string] $Newer,
    [Parameter(Mandatory)] [string] $Shots
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, UIAutomationClientsideProviders, System.Drawing
# Set when UI Automation does not know the controls. The run then goes on with window messages, to tell as much as it
# can, and fails at the end: screen readers depend on UI Automation. The rows are then known by their place only.
$script:isBlind = $false

# What knows the controls of Win32. Left to find it by itself, UI Automation finds nothing when called from PowerShell,
# and every control is a Pane. RegisterClientSideProviderAssembly, which looks for the type by the name of the
# assembly, threw a NullReferenceException on the build machine. So the type is found without regard to case, and its
# table is registered, before anything of UI Automation is used.
$assembly = $null
try {
    $assembly = [AppDomain]::CurrentDomain.GetAssemblies() |
        Where-Object { $_.GetName().Name -eq 'UIAutomationClientsideProviders' } | Select-Object -First 1
    $type = $assembly.GetTypes() | Where-Object { $_.Name -eq 'UIAutomationClientSideProviders' } |
        Select-Object -First 1
    $flags = [System.Reflection.BindingFlags] 'Static, Public, NonPublic'
    $table = [System.Windows.Automation.ClientSideProviderDescription[]] `
        $type.GetField('ClientSideProviderDescriptionTable', $flags).GetValue($null)
    [System.Windows.Automation.ClientSettings]::RegisterClientSideProviders($table)
    Write-Host "client-side providers of UI Automation are registered: $($table.Count) from $($type.FullName)"
}
catch {
    $script:isBlind = $true
    Write-Host "FAILED: the client-side providers of UI Automation cannot be registered. $($_.Exception)"
    if ($assembly) {
        Write-Host "assembly: $($assembly.FullName)"
        # Some types of an assembly may not load; those that do are still named.
        try { $types = $assembly.GetTypes() }
        catch { $types = $_.Exception.GetBaseException().Types }
        $types | Where-Object { $_ -and $_.FullName -like '*Provider*' } | Select-Object -First 20 |
            ForEach-Object { Write-Host "  type: $($_.FullName)" }
    }
}

Add-Type -Namespace FastTry -Name Native -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr w, IntPtr after, int x, int y, int cx, int cy, uint flags);
[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr w, uint message, IntPtr wparam, IntPtr lparam);
[DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr w, uint message, IntPtr wparam, IntPtr lparam);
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

# The places of the rows, for when they cannot be read.
$rowAt = @{ FastSetup = 0; FastPdf = 1 }

$programs = Join-Path $env:ProgramFiles 'Fast'
$pdf = Join-Path $programs 'FastPdf\FastPdf.exe'
$setting = Join-Path $env:LOCALAPPDATA 'FastSetup\folder.txt'
$themes = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'

# Only what this script started is closed by it.
$started = New-Object System.Collections.ArrayList
$script:process = $null
$script:window = $null

function Wait-For([string] $what, [scriptblock] $check, [int] $seconds = 20) {
    $until = [DateTime]::UtcNow.AddSeconds($seconds)
    $trouble = ''
    while ([DateTime]::UtcNow -lt $until) {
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

function Post-Key([int] $key) {
    # WM_KEYDOWN to the list.
    $list = [IntPtr] (By-Id $ListId).Current.NativeWindowHandle
    [void][FastTry.Native]::PostMessageW($list, 0x100, [IntPtr] $key, [IntPtr]::Zero)
}

function Count-Rows {
    if (-not $script:isBlind) { return @(Get-Rows).Count }
    # LVM_GETITEMCOUNT, which needs no memory in the other process.
    $list = [IntPtr] (By-Id $ListId).Current.NativeWindowHandle
    [int] [FastTry.Native]::SendMessageW($list, 0x1004, [IntPtr]::Zero, [IntPtr]::Zero)
}

function Select-Row([string] $name) {
    if (-not $script:isBlind) {
        (Get-Row $name).Item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
        return
    }
    # Home, then down to the row.
    Post-Key 0x24
    for ($at = 0; $at -lt $rowAt[$name]; $at++) { Post-Key 0x28 }
}

function Wait-Row([string] $name, [string] $state) {
    if ($script:isBlind) {
        Write-Host "not looked at without UI Automation: the row of $name should say '$state'"
        return
    }
    [void](Wait-For "the row of $name to say '$state'" {
            $row = Get-Row $name
            $row -and $row.Text.Contains($state)
        })
    Write-Host "row: $((Get-Row $name).Text)"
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

# The check box of a row, which is offered by the row itself or by a part of it.
function Switch-Row([string] $name) {
    if ($script:isBlind) {
        # Space toggles the row that has the focus.
        Select-Row $name
        Post-Key 0x20
        return
    }
    $row = Get-Row $name
    foreach ($part in @($row.Item) + @($row.Item.FindAll($Descendants, $Every))) {
        $toggle = $null
        if ($part.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref] $toggle)) {
            # The window takes the wish and sets the box itself, which the caller of Toggle may not expect.
            try { $toggle.Toggle() } catch { Write-Host "Toggle said: $_" }
            return
        }
    }
    $offered = @($row.Item.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName }) -join ', '
    throw "no TogglePattern on the row of $name; it offers: $offered"
}

function Start-Window {
    $script:process = Start-Process -FilePath $Setup -PassThru
    [void]$started.Add($script:process)
    $ofProcess = New-Object System.Windows.Automation.PropertyCondition($Element::ProcessIdProperty, $script:process.Id)
    $ofClass = New-Object System.Windows.Automation.PropertyCondition($Element::ClassNameProperty, 'FastSetup')
    $both = [System.Windows.Automation.AndCondition]::new($ofProcess, $ofClass)
    $script:window = Wait-For 'the window' { $Element::RootElement.FindFirst($Children, $both) }
    # Without the providers every control is a Pane, and waiting would not help. 101 is the first button.
    $button = (By-Id 101).Current.ControlType
    $list = (By-Id $ListId).Current.ControlType
    $types = [System.Windows.Automation.ControlType]::List, [System.Windows.Automation.ControlType]::DataGrid
    if ($button -ne [System.Windows.Automation.ControlType]::Button -or $types -notcontains $list) {
        $script:isBlind = $true
        Write-Host ("FAILED: UI Automation takes control 101 for $($button.ProgrammaticName), not a Button, or 100 for " +
            "$($list.ProgrammaticName), not a List or DataGrid. Going on with window messages.")
        Show-Windows
    }
    [void](Wait-For 'the list' { (By-Id $AgainId).Current.IsEnabled -and (Count-Rows) -ge 2 })
}

function Close-Window {
    Press $CloseId
    [void](Wait-For 'the window to close' { $script:process.HasExited })
}

function Save-Screenshot([string] $name) {
    $handle = [IntPtr] $script:window.Current.NativeWindowHandle
    # Above all other windows (-1), neither moved nor sized (3).
    [void][FastTry.Native]::SetWindowPos($handle, [IntPtr] -1, 0, 0, 0, 0, 3)
    Start-Sleep -Milliseconds 500
    $area = $script:window.Current.BoundingRectangle
    $picture = New-Object System.Drawing.Bitmap([int] $area.Width, [int] $area.Height)
    $drawing = [System.Drawing.Graphics]::FromImage($picture)
    $drawing.CopyFromScreen([int] $area.X, [int] $area.Y, 0, 0, $picture.Size)
    $file = Join-Path $Shots "$name.png"
    $picture.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
    $drawing.Dispose()
    $picture.Dispose()
    # Also into the log, for whoever can read that but not download the files.
    $text = [Convert]::ToBase64String([System.IO.File]::ReadAllBytes($file))
    Write-Host "::group::screenshot $name"
    Write-Host "picture $name"
    for ($at = 0; $at -lt $text.Length; $at += 4000) {
        Write-Host $text.Substring($at, [Math]::Min(4000, $text.Length - $at))
    }
    Write-Host 'end of picture'
    Write-Host '::endgroup::'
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

function Set-Theme($light) {
    Set-ItemProperty -Path $themes -Name AppsUseLightTheme -Value $light -Type DWord
}

$clock = [System.Diagnostics.Stopwatch]::StartNew()
[void](New-Item -ItemType Directory -Force $Shots)
if (-not (Test-Path $themes)) { [void](New-Item -Path $themes -Force) }
$lightBefore = (Get-ItemProperty -Path $themes).AppsUseLightTheme
$blocker = $null
$code = 0
try {
    Set-Theme 1
    Start-Window
    Wait-Row 'FastSetup' '已安裝 1.0.1'
    Wait-Row 'FastPdf' '可安裝 1.16.0'

    # FastSetup is installed already, so a new program is not chosen by itself.
    Switch-Row 'FastPdf'
    [void](Wait-Button $MainId '安裝 1 項')
    Save-Screenshot 'light'

    # Forgotten here, to see that the installation remembers the folder again.
    Remove-Item $setting
    Press $MainId '安裝 1 項'
    Wait-Sentence '已安裝 FastPdf。' 30
    $cmd = Get-FileHash (Join-Path $env:SystemRoot 'System32\cmd.exe')
    Assert ((Get-FileHash $pdf).Hash -eq $cmd.Hash) "$pdf is the released file"
    Assert ([System.IO.File]::ReadAllText($setting) -eq $Releases) "$setting names $Releases"
    Wait-Row 'FastPdf' '已是最新 1.16.0'
    Save-Screenshot 'installed'

    # A program that runs is not replaced.
    $blocker = Start-Process -FilePath $pdf -ArgumentList '/d', '/k' -WindowStyle Hidden -PassThru
    [void]$started.Add($blocker)
    Copy-Item (Join-Path $Newer '*') $Releases -Force
    Get-ChildItem $Releases | Where-Object { -not (Test-Path (Join-Path $Newer $_.Name)) } | Remove-Item
    Press $AgainId
    Wait-Row 'FastPdf' '1.16.0 → 1.17.0'
    Press $MainId '安裝 1 項'
    Wait-Sentence '請先存檔並關閉 FastPdf，再試一次。'
    Wait-Row 'FastPdf' '執行中，請先關閉'
    Assert ((Get-FileHash $pdf).Hash -eq $cmd.Hash) "$pdf is unchanged while it runs"
    Save-Screenshot 'running'
    $blocker.Kill()
    Assert ($blocker.WaitForExit(10000)) 'the program that was run has ended'

    # Removal needs a second press.
    Select-Row 'FastPdf'
    Press $RemoveId
    Wait-Sentence '要移除 FastPdf 嗎？'
    [void](Wait-Button $MainId '移除 FastPdf')
    Start-Sleep -Milliseconds 500
    Assert (Test-Path $pdf) "$pdf is still there before the second press"
    Save-Screenshot 'asking-to-remove'
    Press $MainId '移除 FastPdf'
    Wait-Sentence '已移除 FastPdf。' 30
    Assert (-not (Test-Path $pdf)) "$pdf is gone"
    Close-Window

    Set-Theme 0
    Start-Window
    Save-Screenshot 'dark'
    Close-Window
    if ($script:isBlind) {
        Write-Host 'FAILED: UI Automation does not know the controls (see above); the rest was done with window messages.'
        $code = 1
    }
    else { Write-Host ("the window did as expected, in {0:N0} s" -f $clock.Elapsed.TotalSeconds) }
}
catch {
    Write-Host "FAILED: $_"
    Write-Host $_.ScriptStackTrace
    try {
        Show-Windows
        if ($script:window -and -not $script:process.HasExited) { Save-Screenshot 'failure' }
    }
    catch { Write-Host "the window cannot be shown: $_" }
    $code = 1
}
finally {
    foreach ($own in $started) {
        if (-not $own.HasExited) { $own.Kill() }
    }
    if ($null -eq $lightBefore) { Remove-ItemProperty -Path $themes -Name AppsUseLightTheme -ErrorAction SilentlyContinue }
    else { Set-Theme $lightBefore }
}
exit $code
