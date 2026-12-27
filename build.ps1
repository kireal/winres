#Requires -Version 5.1
<#
.SYNOPSIS
    Check, build and package the portable Windows x64 version of WinRes.
.EXAMPLE
    .\build.ps1 -Check
.EXAMPLE
    .\build.ps1 -Check -OutputDirectory .\dist\preview
#>
[CmdletBinding()]
param(
    [switch] $Check,
    [ValidateRange(1,128)] [int] $Jobs = 6,
    [ValidateNotNullOrEmpty()] [string] $OutputDirectory = (Join-Path $PSScriptRoot 'dist')
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'
$dist = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
$oldPath = $env:Path

function Invoke-ProjectCargo {
    param([string[]] $Arguments)
    & cargo.exe @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "Cargo exited with $LASTEXITCODE"
    }
}

function New-VerifiedPackage {
    param([string] $Base, [string] $Destination, [string[]] $Files)
    $temp = Join-Path $dist ("package-" + [Guid]::NewGuid().ToString('N') + ".tmp")
    try {
        $zip = [IO.Compression.ZipFile]::Open($temp, [IO.Compression.ZipArchiveMode]::Create)
        try {
            foreach ($name in $Files) {
                [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                    $zip, (Join-Path $Base $name), $name, [IO.Compression.CompressionLevel]::Optimal
                )
            }
        } finally {
            $zip.Dispose()
        }
        # Verify decompressed bytes before replacing an earlier package.
        $check = [IO.Compression.ZipFile]::OpenRead($temp)
        try {
            if ($check.Entries.Count -ne $Files.Length) { throw 'Unexpected ZIP entry count.' }
            foreach ($name in $Files) {
                $sourceHash = (Get-FileHash -LiteralPath (Join-Path $Base $name) -Algorithm SHA256).Hash
                $stream = $check.GetEntry($name).Open()
                try {
                    $entryHash = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash
                    if ($sourceHash -ne $entryHash) { throw "ZIP verification failed for $name" }
                } finally {
                    $stream.Dispose()
                }
            }
        } finally {
            $check.Dispose()
        }
        Move-Item -LiteralPath $temp -Destination $Destination -Force
    } finally {
        if (Test-Path -LiteralPath $temp -PathType Leaf) {
            Remove-Item -LiteralPath $temp
        }
    }
}

Push-Location -LiteralPath $root
try {
    if (-not (Get-Command cargo.exe -ErrorAction SilentlyContinue)) {
        $env:Path = "$(Join-Path $HOME '.cargo\bin');$oldPath"
    }
    if (-not (Get-Command cargo.exe -ErrorAction SilentlyContinue)) {
        throw 'Install Rust with the Windows MSVC toolchain, then run this script again.'
    }
    if ($Check) {
        Invoke-ProjectCargo -Arguments @('fmt', '--all', '--', '--check')
        Invoke-ProjectCargo -Arguments @('clippy', '--locked', '--all-targets', '-j', $Jobs, '--', '-D', 'warnings')
        Invoke-ProjectCargo -Arguments @('test', '--locked', '-j', $Jobs)
    }

    # Use the static Windows C runtime for the distributed app. An explicit
    # target keeps the host build scripts and procedural macros independent.
    # Rust panic locations can otherwise embed the local Windows account and
    # checkout path. Encode argument boundaries to support spaces in paths.
    $flags = @('-Ctarget-feature=+crt-static', "--remap-path-prefix=$HOME=/user")
    if ($env:CARGO_HOME) { $flags += "--remap-path-prefix=$env:CARGO_HOME=/cargo" }
    $flags += "--remap-path-prefix=$root=/winres"
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    $binary = $null
    $icon = $null
    $messages = & cargo.exe build --release --target $target --locked -j $Jobs --message-format=json-render-diagnostics
    if ($LASTEXITCODE -ne 0) { throw "Release build exited with $LASTEXITCODE" }
    foreach ($line in $messages) {
        $message = $line | ConvertFrom-Json
        if ($message.reason -eq 'compiler-artifact' -and $message.target.name -eq 'winres' -and $message.executable) {
            $binary = $message.executable
        }
        if ($message.reason -eq 'build-script-executed' -and $message.out_dir) {
            $candidate = Join-Path $message.out_dir 'WinRes.ico'
            if (Test-Path -LiteralPath $candidate -PathType Leaf) { $icon = $candidate }
        }
    }
    if (-not $binary -or -not $icon) { throw 'Cargo did not report both the WinRes executable and icon.' }

    [void][IO.Directory]::CreateDirectory($dist)
    [void][IO.Directory]::CreateDirectory((Join-Path $dist 'docs'))
    $exe = Join-Path $dist 'WinRes.exe'
    Copy-Item -LiteralPath $binary -Destination $exe -Force
    Copy-Item -LiteralPath $icon -Destination (Join-Path $dist 'WinRes.ico') -Force
    foreach ($file in @('README.md', 'CONTRIBUTING.md', 'LICENSE')) {
        Copy-Item -LiteralPath (Join-Path $root $file) -Destination $dist -Force
    }
    foreach ($asset in @('WinRes.png','CPU.png','Containers.png','Sources.md','Guide.md')) {
        Copy-Item -LiteralPath (Join-Path $root "docs\$asset") -Destination (Join-Path $dist 'docs') -Force
    }
    & (Join-Path $root 'scripts\Notices.ps1') -Path (Join-Path $dist 'THIRD-PARTY.txt')

    $bundled = (Get-FileHash -LiteralPath (Join-Path $root 'THIRD-PARTY.txt')).Hash
    if ((Get-FileHash -LiteralPath (Join-Path $dist 'THIRD-PARTY.txt')).Hash -ne $bundled) {
        throw 'Update the embedded notices with ./scripts/Notices.ps1 -Path THIRD-PARTY.txt'
    }

    # Explicit allowlist. Do not include local settings, tools or scratch output.
    $package = Join-Path $dist 'WinRes-windows-x64.zip'
    $source = Join-Path $dist 'WinRes-source.zip'
    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $portableFiles = @(
        'WinRes.exe', 'WinRes.ico', 'README.md', 'CONTRIBUTING.md', 'LICENSE', 'docs/WinRes.png', 'docs/CPU.png', 'docs/Containers.png', 'docs/Sources.md', 'docs/Guide.md', 'THIRD-PARTY.txt'
    )
    $sysroot = (& rustc.exe --print sysroot)
    if ($LASTEXITCODE -ne 0) { throw 'Unable to locate the Rust toolchain' }
    $runtimeNotices = Join-Path $sysroot 'share\doc\rust\COPYRIGHT-library.html'
    if (Test-Path -LiteralPath $runtimeNotices -PathType Leaf) {
        Copy-Item -LiteralPath $runtimeNotices -Destination (Join-Path $dist 'RUST-LIBRARY.html') -Force
        $portableFiles += 'RUST-LIBRARY.html'
    }
    New-VerifiedPackage -Base $dist -Destination $package -Files $portableFiles
    $sourceFiles = @(
        '.gitattributes', '.github/workflows/windows.yml', 'CONTRIBUTING.md', 'LICENSE', 'THIRD-PARTY.txt',
        '.gitignore', 'Cargo.toml', 'Cargo.lock', 'build.rs', 'build.ps1', 'scripts/Notices.ps1',
        'README.md', 'docs/WinRes.png', 'docs/CPU.png', 'docs/Containers.png', 'docs/Sources.md', 'docs/Guide.md',
        'assets/lookout.rs', 'assets/mascot.rs', 'assets/skyline.rs',
        'assets/fonts/Geist-Medium.ttf', 'assets/fonts/geist-OFL.txt',
        'assets/fonts/Jersey10-Regular.ttf', 'assets/fonts/jersey10-OFL.txt',
        'assets/fonts/JetBrainsMono-Medium.ttf', 'assets/fonts/jetbrainsmono-OFL.txt',
        'assets/licenses/accesskit-LICENSE.chromium', 'assets/licenses/rust-LICENSE-MIT'
    )
    if (Test-Path -LiteralPath (Join-Path $root '.git')) {
        # Exclude untracked experiments when packaging a working checkout.
        $modules = & git.exe ls-files --cached -- 'src/*.rs'
        if ($LASTEXITCODE -ne 0 -or -not $modules) { throw 'Unable to enumerate tracked Rust modules.' }
        $sourceFiles += $modules
    } else {
        # The published source ZIP is also a standalone build input.
        $sourceFiles += Get-ChildItem -LiteralPath (Join-Path $root 'src') -Recurse -File -Filter '*.rs' |
            Sort-Object FullName | ForEach-Object { $_.FullName.Substring($root.Length + 1).Replace('\','/') }
    }
    New-VerifiedPackage -Base $root -Destination $source -Files $sourceFiles
    $checksums = foreach ($file in @($exe, $package, $source)) {
        $hash = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $([IO.Path]::GetFileName($file))"
    }
    [IO.File]::WriteAllText((Join-Path $dist 'SHA256SUMS.txt'), ($checksums -join [char]10) + [char]10, [Text.Encoding]::ASCII)
    Write-Output "Packaged $package"
    Write-Output $checksums
} finally {
    Pop-Location
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    $env:Path = $oldPath
}
