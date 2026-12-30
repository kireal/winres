#Requires -Version 5.1
# Exercise the packaged viewer UI with simulated readings, without running a
# listener, opening a user's browser profile or sharing a real viewer link.
[CmdletBinding()]
param([switch] $GenerateOnly, [string] $Edge = (Join-Path ${env:ProgramFiles(x86)} 'Microsoft\Edge\Application\msedge.exe'))

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $GenerateOnly -and -not (Test-Path -LiteralPath $Edge -PathType Leaf)) {
    throw 'Specify the path to Microsoft Edge with -Edge.'
}
function Read-ViewerSource([string] $Name) {
    [IO.File]::ReadAllText((Join-Path $root "src\viewer\$Name"))
}
$cases = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'viewer-cases.js')).Trim()
$styles = (Read-ViewerSource 'viewer.css') + [char]10 + (Read-ViewerSource 'inspect.css')
# Use the exact embedded presets with the same data order as the native viewer.
$presets = @('night', 'expanse', 'winamp', 'cascade', 'studio') | ForEach-Object {
    [IO.File]::ReadAllText((Join-Path $root "themes\$_\theme.json")).Replace('<', '\u003c')
}
$logic = "const WinResPresets=[$($presets -join ',')];" + [char]10 + (Read-ViewerSource 'charts.js') + [char]10 + (Read-ViewerSource 'inspect.js')
$template = (Read-ViewerSource 'index.html') -replace '(?m)^\s*<(?:link|script) .+$',''
$template = $template.Replace('</head>', @"
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'">
<style>$styles</style></head>
"@)
$gallery = Join-Path $root 'docs\themes'
$galleryPage = [IO.File]::ReadAllText((Join-Path $gallery 'index.html'))
$galleryPage = $galleryPage.Replace('<head>', '<head><base href="../../docs/themes/">')
$galleryPage = $galleryPage.Replace('<script defer src="gallery.js"></script>', '')
$galleryLogic = [IO.File]::ReadAllText((Join-Path $gallery 'gallery.js'))
$galleryChecks = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'gallery-cases.js'))
$widths = @(320,390,768,1024,1440)
$body = '<!doctype html><meta charset="utf-8"><title>WinRes viewer checks</title>'
foreach ($w in $widths) {
    $test = @"
<script>
window.expectedWidth = $w;
try {
$logic
const result =
$cases
;
parent.document.getElementById('w$w').textContent = result;
} catch (e) {
  parent.document.getElementById('w$w').textContent = String(e);
}
</script></body>
"@
    $page = [Net.WebUtility]::HtmlEncode($template.Replace('</body>', $test))
    $body += "<output id=""w$w"">pending</output><iframe width=""$w"" height=""844"" srcdoc=""$page""></iframe>"
    $controls = @"
<script>
window.expectedWidth = $w;
const WinResPresets=[$($presets -join ',')];
try {
$galleryLogic
const result =
$galleryChecks
;
parent.document.getElementById('g$w').textContent = result;
} catch (e) {
  parent.document.getElementById('g$w').textContent = String(e);
}
</script></body>
"@
    $sample = [Net.WebUtility]::HtmlEncode($galleryPage.Replace('</body>', $controls))
    $body += "<output id=""g$w"">pending</output><iframe width=""$w"" height=""844"" srcdoc=""$sample""></iframe>"
}
# Retain the page and test results under target for inspection.
$work = [IO.Directory]::CreateDirectory((Join-Path $root 'target\viewer-test')).FullName
$run = [IO.Directory]::CreateDirectory((Join-Path $work ([guid]::NewGuid().ToString('N')))).FullName
$profile = Join-Path $run 'profile'
$page = Join-Path $work 'test.html'
[IO.File]::WriteAllText($page, $body, [Text.UTF8Encoding]::new($false))
if ($GenerateOnly) { Write-Output $page; return }
$out = Join-Path $run 'dom.txt'
$flags = @('--headless=new', '--disable-extensions', '--disable-background-networking',
    '--disable-sync', '--no-first-run', '--no-default-browser-check',
    '--disable-component-update', '--no-pings', '--no-proxy-server',
    '--disable-gpu', '--dump-dom', "--user-data-dir=""$profile""", ([uri]$page).AbsoluteUri)
$p = Start-Process -FilePath $Edge -ArgumentList $flags -WindowStyle Hidden -PassThru -RedirectStandardOutput $out -RedirectStandardError (Join-Path $run 'edge.txt')
if (-not $p.WaitForExit(45000)) {
    throw 'Edge timed out waiting for viewer tests.'
}
$p.WaitForExit()
# Redirection can finish after the parent exits. Give the writer a moment
# to release its handle, without accepting a partially written test result.
$deadline = [DateTime]::UtcNow.AddSeconds(10)
do {
    try {
        $html = [IO.File]::ReadAllText($out)
        if ($html.Contains('</html>') -or [DateTime]::UtcNow -ge $deadline) { break }
    } catch [IO.IOException] {
        if ([DateTime]::UtcNow -ge $deadline) { throw }
    }
    Start-Sleep -Milliseconds 100
} while ($true)
# Some Edge installations exit successfully without writing the requested DOM.
# Fall back only when there was no page to check. A failed assertion or an
# explicitly selected browser must always fail the build.
if (-not $PSBoundParameters.ContainsKey('Edge') -and $p.ExitCode -eq 0 -and [string]::IsNullOrWhiteSpace($html)) {
    $chrome = Join-Path $env:ProgramFiles 'Google\Chrome\Application\chrome.exe'
    if (Test-Path -LiteralPath $chrome -PathType Leaf) {
        Write-Warning 'Edge returned an empty page. Running the same viewer checks with Chrome.'
        & $PSCommandPath -Edge $chrome
        return
    }
}
foreach ($w in $widths) {
    $result = [regex]::Match($html, "<output id=""w$w"">([^<]+)</output>").Groups[1].Value
    if ($result -ne 'pass') { throw "Viewer at $w px failed ($result). Browser exit $($p.ExitCode)" }
    $result = [regex]::Match($html, "<output id=""g$w"">([^<]+)</output>").Groups[1].Value
    if ($result -ne 'pass') { throw "Gallery at $w px failed ($result). Browser exit $($p.ExitCode)" }
    Write-Output "Viewer and gallery at $w px passed."
}
