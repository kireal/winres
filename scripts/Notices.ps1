#Requires -Version 5.1
<#
.SYNOPSIS
    Write third-party notices for WinRes from the local, locked Windows dependency graph.
.EXAMPLE
    .\scripts\Notices.ps1 -Path .work\notices-check.txt
#>
[CmdletBinding()]
param([string] $Path = (Join-Path $PSScriptRoot '..\dist\THIRD-PARTY.txt'))

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'
$utf8 = [Text.UTF8Encoding]::new($false, $true)
$lf = [char]10

# Read Cargo's UTF-8 output directly so Windows PowerShell does not reinterpret
# non-ASCII package metadata using the current console code page.
$cargo = Get-Command cargo.exe -CommandType Application -ErrorAction SilentlyContinue |
    Select-Object -First 1
$start = [Diagnostics.ProcessStartInfo]::new()
$start.FileName = if ($cargo) { $cargo.Source } else { Join-Path $HOME '.cargo\bin\cargo.exe' }
$start.WorkingDirectory = $root
$start.Arguments = "metadata --locked --filter-platform $target --format-version 1 --offline"
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.RedirectStandardOutput = $true
$start.StandardOutputEncoding = $utf8
$process = [Diagnostics.Process]::Start($start)
try {
    $json = $process.StandardOutput.ReadToEnd()
    $process.WaitForExit()
    if ($process.ExitCode -ne 0) { throw 'Cargo metadata failed. Check Cargo.lock and the local crate cache.' }
} finally {
    $process.Dispose()
}
$metadata = ConvertFrom-Json -InputObject $json

# Walk both kinds of edges. A crate used by the app and a build script gets
# both flags. A proc macro and its dependencies run on the build host.
$packages = @{}
$nodes = @{}
$roles = @{}
foreach ($package in $metadata.packages) { $packages[$package.id] = $package }
foreach ($node in $metadata.resolve.nodes) { $nodes[$node.id] = $node }
function Add-CrateRole([string] $Id, [int] $Role) {
    if ($roles[$Id] -band $Role) { return }
    $roles[$Id] = [int]$roles[$Id] -bor $Role
    foreach ($edge in $nodes[$Id].deps) {
        foreach ($kind in $edge.dep_kinds) {
            if ($kind.kind -eq 'dev') { continue }
            $child = $Role
            if ($kind.kind -eq 'build' -or $packages[$edge.pkg].targets.kind -contains 'proc-macro') {
                $child = 2
            }
            Add-CrateRole $edge.pkg $child
        }
    }
}
$app = $metadata.resolve.root
Add-CrateRole $app 1
$roles.Remove($app)
$crates = @{}
foreach ($id in $roles.Keys) {
    $p = $packages[$id]
    $crates.Add("$($p.name) $($p.version)", $p)
}
[string[]] $names = $crates.Keys
[Array]::Sort($names, [StringComparer]::Ordinal)

# Keep line breaks and original copyright notices. Share identical texts,
# including across multiple versions of the same dependency.
$numbers = [Collections.Generic.Dictionary[string,int]]::new([StringComparer]::Ordinal)
$texts = [Collections.Generic.List[string]]::new()
function Add-Notice([string] $Body) {
    $text = ($Body -replace '\r\n?', $lf).Trim($lf)
    if ([string]::IsNullOrWhiteSpace($text)) { throw "Empty notice in $name" }
    if (!$numbers.ContainsKey($text)) {
        $texts.Add($text)
        $numbers.Add($text, $texts.Count)
    }
    '[{0:D3}]' -f $numbers[$text]
}
function Add-NoticeFile([string] $File) {
    Add-Notice ([IO.File]::ReadAllText($File, $utf8))
}
function Get-CrateText([string] $Crate, [string] $File) {
    foreach ($key in $names) {
        if ($crates[$key].name -eq $Crate) {
            $dir = Split-Path -Parent $crates[$key].manifest_path
            return [IO.File]::ReadAllText((Join-Path $dir $File), $utf8)
        }
    }
    throw "No local source for $Crate / $File"
}
function Get-HeaderCopyright([string] $File) {
    foreach ($line in [IO.File]::ReadLines($File, $utf8)) {
        if ($line -cmatch '^(?:// )?(Copyright .*)$') { return $Matches[1] }
    }
    throw "Missing copyright header in $File"
}

# The two standard font licenses omit the font-specific notice. Read the
# Windows Unicode copyright record (name ID 0) from the actual TrueType file.
function Get-FontCopyright([string] $File) {
    $bytes = [IO.File]::ReadAllBytes($File)
    function Read-U16([int] $Offset) { 256 * $bytes[$Offset] + $bytes[$Offset + 1] }
    $end = 12 + 16 * (Read-U16 4)
    for ($i = 12; $i -lt $end; $i += 16) {
        if ([Text.Encoding]::ASCII.GetString($bytes, $i, 4) -cne 'name') { continue }
        $table = (Read-U16 ($i + 8)) * 65536 + (Read-U16 ($i + 10))
        $records = Read-U16 ($table + 2)
        $strings = $table + (Read-U16 ($table + 4))
        for ($j = 0; $j -lt $records; $j++) {
            $record = $table + 6 + 12 * $j
            if ((Read-U16 $record) -eq 3 -and (Read-U16 ($record + 6)) -eq 0) {
                $length = Read-U16 ($record + 8)
                $offset = $strings + (Read-U16 ($record + 10))
                return [Text.Encoding]::BigEndianUnicode.GetString($bytes, $offset, $length)
            }
        }
    }
    throw "Missing copyright record in $File"
}

# Some published .crate archives omit their repository-level licenses. Use
# complete, uncustomized copies of the same standard terms from the graph.
$apache = Get-CrateText 'self_cell' 'LICENSE-APACHE'
$boost = Get-CrateText 'error-code' 'LICENSE'
if (!$apache.Contains('Copyright [yyyy] [name of copyright owner]') -or
    !$boost.StartsWith('Boost Software License - Version 1.0')) {
    throw 'Shared license templates changed. Review the current crate sources.'
}

$lines = [Collections.Generic.List[string]]::new()
$lines.Add("WinRes $($packages[$app].version) third-party notices")
$lines.Add("Windows target $target")
$lines.Add('')
$lines.Add('SHARED MONITOR CODE, THEME ARTWORK AND OPTIONAL REMOTE COLLECTORS')
$lines.Add("  MacRes and WinRes, MIT  $(Add-NoticeFile (Join-Path $root 'LICENSE'))")
$lines.Add('  https://github.com/kireal/macres/tree/ef9311a0aba2cdd3edeb246b855540fcc686ac54')
$lines.Add('  The universal MacResSampler matches MacRes v0.6.0.')
$lines.Add('  https://github.com/kireal/macres/releases/tag/v0.6.0')
$lines.Add('  Local history uses the SQLite amalgamation included with libsqlite3-sys.')
$lines.Add('  SQLite is in the public domain. https://sqlite.org/copyright.html')
$lines.Add('')
$lines.Add('APPLICATION FONTS')
$fontDir = Join-Path $root 'assets\fonts'
[string[]] $fonts = Get-ChildItem -LiteralPath $fontDir -File -Filter '*.ttf' | ForEach-Object Name
[Array]::Sort($fonts, [StringComparer]::Ordinal)
foreach ($font in $fonts) {
    $family = $font.Split('-')[0].ToLowerInvariant()
    $ref = Add-NoticeFile (Join-Path $fontDir "$family-OFL.txt")
    $lines.Add("  $font  OFL-1.1  $ref")
}
$lines.Add('')
$lines.Add("RUST PACKAGES ($($names.Count))")
$lines.Add('Headings give the Cargo license expression. OR marks alternatives and AND combines terms.')
$lines.Add('Each row identifies the applicable license choice and references the numbered texts below.')
$lines.Add('Build dependencies include procedural macros. Additional notices follow their package.')
$lines.Add('Shared Apache-2.0 and BSL-1.0 texts come from self_cell and error-code respectively.')

$groups = @{}
foreach ($name in $names) {
    $p = $crates[$name]
    $base = Split-Path -Parent $p.manifest_path
    $declared = $p.license -replace '^MIT/Apache-2\.0$', 'MIT OR Apache-2.0'
    $role = @('', 'runtime', 'build', 'runtime + build')[$roles[$p.id]]
    $files = @(Get-ChildItem -LiteralPath $base -File)
    $mit = $files | Where-Object Name -Match '^LICENSE-MIT($|\.)' | Select-Object -First 1
    $main = $files | Where-Object Name -Match '^LICEN[CS]E(\.md|\.txt)?$' | Select-Object -First 1
    $options = @($declared -split ' AND ')
    if ($options[0] -match ' OR ') {
        $choices = $options[0].Trim('()') -split ' OR '
        if ($mit -and $choices -contains 'MIT') { $options[0] = 'MIT' }
        elseif ($choices -contains 'Apache-2.0') { $options[0] = 'Apache-2.0' }
        else { throw "Review license alternatives for $name ($declared)" }
    }
    $refs = foreach ($license in $options) {
        switch ($license) {
            'Apache-2.0' {
                $file = $files | Where-Object Name -Match '^LICENSE-APACHE' | Select-Object -First 1
                if ($file) { Add-NoticeFile $file.FullName }
                elseif ($main) { Add-NoticeFile $main.FullName }
                else { Add-Notice $apache }
            }
            'MIT' {
                if ($mit) { Add-NoticeFile $mit.FullName }
                elseif ($p.name -eq 'dpi') { Add-NoticeFile (Join-Path $base 'LICENSE-LIBM-MIT') }
                else { Add-NoticeFile $main.FullName }
            }
            'BSL-1.0' { Add-Notice $boost }
            'ISC' { Add-NoticeFile $main.FullName }
            'Zlib' { Add-NoticeFile $main.FullName }
            'Unicode-3.0' {
                if ($main) { Add-NoticeFile $main.FullName }
                else { Add-NoticeFile (Join-Path $base 'LICENSE-UNICODE') }
            }
            'OFL-1.1' { Add-NoticeFile (Join-Path $base 'fonts\OFL.txt') }
            'Ubuntu-font-1.0' { Add-NoticeFile (Join-Path $base 'fonts\UFL.txt') }
            default { throw "Review license for $name ($declared)" }
        }
    }
    if (!$groups.ContainsKey($declared)) { $groups[$declared] = [Collections.Generic.List[string]]::new() }
    $group = $groups[$declared]
    $group.Add("  $name  ($role)  $($options -join ' AND ')  $($refs -join ' ')")
    if ($p.authors.Count) {
        $authors = ($p.authors -replace '\s*<[^>]+>', '') -join ', '
        if ($authors) { $group.Add("    $authors") }
    }
    [string[]] $extra = @($files | Where-Object Name -Match '^(COPYRIGHT|AUTHORS|NOTICES?)(\.|$)' | ForEach-Object Name)
    [Array]::Sort($extra, [StringComparer]::Ordinal)
    foreach ($file in $extra) {
        $group.Add("    $file  $(Add-NoticeFile (Join-Path $base $file))")
    }
    switch ($p.name) {
        'accesskit' {
            $file = Join-Path $root 'assets\licenses\accesskit-LICENSE.chromium'
            foreach ($source in 'src\lib.rs', 'src\geometry.rs') {
                foreach ($line in [IO.File]::ReadLines((Join-Path $base $source), $utf8)) {
                    if ($line.StartsWith('// Copyright')) { $group.Add('    ' + $line.Substring(3)) }
                    if ($line -and !$line.StartsWith('//')) { break }
                }
            }
            $group.Add("    Chromium accessibility code  $(Add-NoticeFile $file)")
        }
        'epaint_default_fonts' {
            $directory = Join-Path $base 'fonts'
            $group.Add("    Hack, DejaVu and Bitstream Vera  $(Add-NoticeFile (Join-Path $directory 'Hack-Regular.txt'))")
            $group.Add("    egui-icons, a subset of emoji-icon-font  $(Add-NoticeFile (Join-Path $directory 'emoji-icon-font-mit-license.txt'))")
            $ubuntu = Get-FontCopyright (Join-Path $directory 'Ubuntu-Light.ttf')
            $noto = Get-FontCopyright (Join-Path $directory 'NotoEmoji-Regular.ttf')
            $group.Add("    Ubuntu Light  $ubuntu  $($refs[2])")
            $group.Add("    Noto Emoji (optional)  $noto  $($refs[1])")
        }
        'gl_generator' { $group.Add("    $(Get-HeaderCopyright (Join-Path $base 'registry\mod.rs'))") }
        'khronos_api' {
            $group.Add("    $(Get-HeaderCopyright (Join-Path $base 'src\lib.rs'))")
            $group.Add("    WGL registry  $(Get-HeaderCopyright (Join-Path $base 'api\xml\wgl.xml'))")
            $egl = Get-CrateText 'khronos_api' 'api_egl\api\egl.xml'
            $notice = [regex]::Match($egl, '(?s)<!--\s*(Copyright .*?)\s*-->').Groups[1].Value
            $group.Add("    EGL registry  $(Add-Notice $notice)")
        }
        'tracing-core' { $group.Add("    spin  $(Add-NoticeFile (Join-Path $base 'src\spin\LICENSE'))") }
    }
}

[string[]] $headings = $groups.Keys
[Array]::Sort($headings, [StringComparer]::Ordinal)
foreach ($heading in $headings) {
    $lines.Add('')
    $lines.Add($heading)
    $lines.AddRange($groups[$heading])
}
$lines.Add('')
$lines.Add('RUST STANDARD LIBRARY')
$runtimeLicense = Join-Path $root 'assets\licenses\rust-LICENSE-MIT'
$lines.Add("  The Rust Project Contributors  MIT  $(Add-NoticeFile $runtimeLicense)")
$lines.Add('  Full standard library credits accompany the portable ZIP when supplied by the toolchain.')
$lines.Add('  https://github.com/rust-lang/rust/blob/main/LICENSE-MIT')
$lines.Add('')
$lines.Add("LICENSES AND NOTICES ($($texts.Count))")
for ($i = 0; $i -lt $texts.Count; $i++) {
    $lines.Add('')
    $lines.Add(('[{0:D3}] ' -f ($i + 1)) + ('-' * 66))
    $lines.Add($texts[$i])
}
$destination = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path)
[void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($destination))
[IO.File]::WriteAllText($destination, (($lines -join $lf) + $lf), $utf8)
Write-Output "Wrote $($names.Count) crates, $($fonts.Count) app fonts and $($texts.Count) unique texts to $destination"
