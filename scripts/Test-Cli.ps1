#Requires -Version 5.1
# Smoke-test the GUI-subsystem EXE through a PowerShell pipeline. Keep this
# separate from live UI tests so a CI worker never needs a desktop or SSH.
[CmdletBinding()]
param([Parameter(Mandatory)][string] $Exe)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
# Error responses are part of the contract. Verify the native code ourselves.
$PSNativeCommandUseErrorActionPreference = $false
$exePath = (Resolve-Path -LiteralPath $Exe).Path
$priorAppData = $env:LOCALAPPDATA
$root = Split-Path -Parent $PSScriptRoot
$profileDir = Join-Path $root ('target\cli tests\' + [Guid]::NewGuid().ToString('N'))

function Invoke-WinResJson([string] $Line, [int] $Expected = 0, [string[]] $Extra = @()) {
    $argv = $Line.Split(' ') + $Extra
    $text = (& $exePath @argv --json | Out-String)
    $code = $LASTEXITCODE
    if ($code -ne $Expected) { throw "$Line returned $code (expected $Expected)" }
    $obj = ConvertFrom-Json -InputObject $text
    if ($obj.schema_version -ne 1) { throw "Unexpected schema from $Line" }
    return $obj
}

# A PowerShell pipe must reach stdin even when WinRes is a GUI executable.
# The same PID on different workers is intentional. Do not use any real data.
function Send-WinResFleet([string] $Body, [switch] $Preview, [int] $Expected = 0) {
    $argv = @('swarm', 'sync', 'win-ci', '--json')
    if ($Preview) { $argv += '--dry-run' }
    $text = ($Body | & $exePath @argv | Out-String)
    if ($LASTEXITCODE -ne $Expected) { throw "Unexpected fleet exit $LASTEXITCODE" }
    $obj = ConvertFrom-Json -InputObject $text
    if ($obj.schema_version -ne 1) { throw 'Unexpected fleet response' }
    return $obj
}

try {
    [void][IO.Directory]::CreateDirectory($profileDir)
    $env:LOCALAPPDATA = $profileDir
    $version = (& $exePath --version | Out-String).Trim()
    $manifest = [IO.File]::ReadAllText((Join-Path $root 'Cargo.toml'))
    $expectedVersion = [regex]::Match($manifest, '(?m)^version = "([^"]+)"').Groups[1].Value
    if ($version -cne "WinRes $expectedVersion") { throw "Unexpected version $version" }

    $null = Invoke-WinResJson 'settings status' 3
    $null = Invoke-WinResJson 'viewer status' 3
    $null = Invoke-WinResJson 'swarm load --since 15m' 3
    $null = Invoke-WinResJson 'swarm load --since invalid' 1
    $catalog = Invoke-WinResJson 'theme list --private'
    if (($catalog.themes.key -join ',') -ne 'night,expanse,winamp,cascade,studio' -or $catalog.issues.Count) {
        throw 'A new profile must offer the five bundled themes'
    }
    $choice = Invoke-WinResJson 'theme set Skye --dry-run'
    if ($choice.running -or $choice.theme -ne 'cascade' -or $choice.saved_theme -ne 'night' -or
        $choice.changed -or -not $choice.would_change) { throw 'Theme preview changed the profile' }
    $null = Invoke-WinResJson 'theme new con' 1
    $null = Invoke-WinResJson 'theme set missing' 1
    $empty = Invoke-WinResJson 'swarm board'
    if ($empty.jobs.Count -ne 0) { throw 'A new board must have no jobs' }
    $preview = Invoke-WinResJson 'swarm add test@fixture.invalid --label Fixture --dry-run'
    if (-not $preview.would_change -or $preview.changed) { throw 'Expected a dry run' }
    if (Test-Path -LiteralPath (Join-Path $profileDir 'WinRes')) { throw 'Read-only commands wrote data' }
    # Exercise local packs through an actual Windows path containing spaces.
    $app = [IO.Directory]::CreateDirectory((Join-Path $profileDir 'WinRes')).FullName
    $source = Join-Path $profileDir 'My theme'
    $dest = Join-Path $app 'Themes\glacier'
    $created = Invoke-WinResJson 'theme new glacier --base cascade --out' -Extra @($source)
    if ($created.installed -or $created.warnings.Count -or $created.guide -ne 'Skye') { throw 'Bad starter pack' }
    $null = Invoke-WinResJson 'theme status'
    $null = Invoke-WinResJson 'theme install' -Extra @($source, '--dry-run')
    if ((Get-ChildItem -LiteralPath $app -Force | Measure-Object).Count) { throw 'Theme preview wrote files' }
    $manifest = Join-Path $source 'theme.json'
    $bytes = [IO.File]::ReadAllText($manifest).Replace('"Skye"', '"River"')
    [IO.File]::WriteAllText($manifest, $bytes, [Text.UTF8Encoding]::new($true))
    [IO.File]::WriteAllText((Join-Path $source 'unrelated.txt'), 'ignored')
    $validated = Invoke-WinResJson 'theme validate' -Extra @($manifest)
    if ($validated.guide -ne 'River' -or $validated.revision -eq $created.revision) { throw 'No revision after edit' }
    $copy = Invoke-WinResJson 'theme install' -Extra @($manifest)
    if (-not $copy.installed -or (Test-Path -LiteralPath (Join-Path $dest 'unrelated.txt'))) { throw 'Bad pack copy' }
    $null = Invoke-WinResJson 'theme install' 2 -Extra @($source)
    $choice = Invoke-WinResJson 'theme set River'
    if ($choice.running -or $choice.saved_theme -ne 'glacier' -or $choice.revision -ne $validated.revision) {
        throw 'Could not select an installed guide while closed'
    }
    if ((Invoke-WinResJson 'theme set glacier').changed) { throw 'Reselecting changed the theme' }
    $portrait = Join-Path $dest 'skye.png'
    [IO.File]::WriteAllText($portrait, 'broken')
    $null = Invoke-WinResJson 'theme validate glacier' 1
    $fallback = Invoke-WinResJson 'theme status'
    if (-not $fallback.fallback -or $fallback.theme -ne 'night' -or $fallback.saved_theme -ne 'glacier') {
        throw 'A damaged pack should fall back without losing the preference'
    }
    Copy-Item -LiteralPath (Join-Path $source 'skye.png') -Destination $portrait -Force
    if ((Invoke-WinResJson 'theme status').theme -ne 'glacier') { throw 'Repaired pack was not picked up' }
    $null = Invoke-WinResJson 'theme set night'

    $add = Invoke-WinResJson 'swarm add test@fixture.invalid --label Fixture'
    if (-not $add.changed -or $add.hosts.Count -ne 1) { throw 'Failed to add fixture' }
    $private = Invoke-WinResJson 'swarm hosts --private'
    if (($private | ConvertTo-Json -Depth 5) -match 'fixture|test@') { throw 'Private output leaked a label' }
    $edit = Invoke-WinResJson 'swarm containers test@fixture.invalid --state on'
    if (-not $edit.hosts[0].containers) { throw 'Container setting was not saved' }
    $remove = Invoke-WinResJson 'swarm remove test@fixture.invalid'
    if (-not $remove.changed -or $remove.hosts.Count -ne 0) { throw 'Failed to remove fixture' }
    $report = @{
        schema_version = 1
        observed_ms = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
        label = 'QA workers'
        workers = @(
            @{ id = 'fixture-a'; state = 'running'; cpus = 2; cpu_pct = 100; processes = @(
                @{ pid = 900; ppid = 0; start_ticks = 81; name = 'dotnet.exe'; command_hint = 'test'
                   launcher = @{ agent = 'TestDriver'; session = 'job-01' }; task = 'Check package' }
            ) },
            @{ id = 'fixture-b'; state = 'running'; cpus = 6; cpu_pct = 0; processes = @(
                @{ pid = 900; ppid = 0; start_ticks = 100; name = 'MSBuild.exe' }
            ) }
        )
    }
    $body = ConvertTo-Json -InputObject $report -Depth 8 -Compress
    $preview = Send-WinResFleet -Body $body -Preview
    if (-not $preview.would_change -or $preview.changed) { throw 'The fleet preview was applied' }
    if (Test-Path -LiteralPath (Join-Path $profileDir 'WinRes\Fleets')) { throw 'Preview wrote a fleet' }
    $saved = Send-WinResFleet -Body $body
    if (-not $saved.changed -or $saved.fleet.cpu_pct -ne 25) { throw 'Incorrect weighted CPU' }
    if ((Send-WinResFleet -Body $body).changed) { throw 'Replaying a report changed it' }
    $invalid = Send-WinResFleet -Body '{"schema_version":1}' -Expected 1
    if ($invalid.reason -ne 'invalid_input') { throw 'Invalid fleet input was accepted' }
    $rows = Invoke-WinResJson 'swarm show win-ci'
    if ($rows.fleet.workers.Count -ne 2 -or $rows.fleet.workers[0].processes[0].command_hint -ne 'test') {
        throw 'Failed to preserve tasks on separate workers'
    }
    $redacted = Invoke-WinResJson 'swarm show win-ci --private'
    if (($redacted | ConvertTo-Json -Depth 10) -match 'win-ci|fixture-|QA workers|TestDriver|job-01|Check package|MSBuild|dotnet|"pid"') {
        throw 'Private output exposed a report identifier'
    }
    if ((Invoke-WinResJson 'swarm hosts').hosts.Count -ne 0) { throw 'Fleet altered saved hosts' }
    if (-not (Invoke-WinResJson 'swarm forget win-ci').changed) { throw 'Forget failed' }
    if ((Invoke-WinResJson 'swarm list').fleets.Count -ne 0) { throw 'Fleet still present' }
    Write-Output "$version passed CLI checks."
} finally {
    $env:LOCALAPPDATA = $priorAppData
}
