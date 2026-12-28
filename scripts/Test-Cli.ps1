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

function Invoke-WinResJson([string] $Line, [int] $Expected = 0) {
    $argv = $Line.Split(' ')
    $text = (& $exePath @argv --json | Out-String)
    $code = $LASTEXITCODE
    if ($code -ne $Expected) { throw "$Line returned $code (expected $Expected)" }
    $obj = ConvertFrom-Json -InputObject $text
    if ($obj.schema_version -ne 1) { throw "Unexpected schema from $Line" }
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
    $empty = Invoke-WinResJson 'swarm board'
    if ($empty.jobs.Count -ne 0) { throw 'A new board must have no jobs' }
    $preview = Invoke-WinResJson 'swarm add test@fixture.invalid --label Fixture --dry-run'
    if (-not $preview.would_change -or $preview.changed) { throw 'Expected a dry run' }
    if (Test-Path -LiteralPath (Join-Path $profileDir 'WinRes')) { throw 'Read-only commands wrote data' }
    $add = Invoke-WinResJson 'swarm add test@fixture.invalid --label Fixture'
    if (-not $add.changed -or $add.hosts.Count -ne 1) { throw 'Failed to add fixture' }
    $private = Invoke-WinResJson 'swarm hosts --private'
    if (($private | ConvertTo-Json -Depth 5) -match 'fixture|test@') { throw 'Private output leaked a label' }
    $edit = Invoke-WinResJson 'swarm containers test@fixture.invalid --state on'
    if (-not $edit.hosts[0].containers) { throw 'Container setting was not saved' }
    $remove = Invoke-WinResJson 'swarm remove test@fixture.invalid'
    if (-not $remove.changed -or $remove.hosts.Count -ne 0) { throw 'Failed to remove fixture' }
    Write-Output "$version passed CLI checks."
} finally {
    $env:LOCALAPPDATA = $priorAppData
}
