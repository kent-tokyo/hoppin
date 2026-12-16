# Smoke test for the Windows zip: unzip into a folder whose path has
# Japanese characters and spaces, start Hoppin through start-hoppin.bat,
# and check the UI and the API. Also checks the port-in-use path.
#
#   pwsh packaging/windows/smoke-test.ps1 -Zip hoppin-0.1.0-windows-x64.zip -Fixture fixtures/cjk/encoded/ja.cp932.csv

param(
    [Parameter(Mandatory)] [string] $Zip,
    [Parameter(Mandatory)] [string] $Fixture,
    [int] $Port = 4597
)
$ErrorActionPreference = 'Stop'

$root = Join-Path ([IO.Path]::GetTempPath()) "hoppin テスト フォルダ"
if (Test-Path $root) { Remove-Item -Recurse -Force $root }
New-Item -ItemType Directory $root | Out-Null
Expand-Archive -Path $Zip -DestinationPath $root
$dir = Get-ChildItem $root -Directory | Select-Object -First 1
$bat = Join-Path $dir.FullName 'start-hoppin.bat'
foreach ($f in 'hoppin.exe', 'start-hoppin.bat', 'README.txt', 'LICENSE') {
    if (-not (Test-Path (Join-Path $dir.FullName $f))) { throw "missing in zip: $f" }
}
Write-Host "unzipped to $($dir.FullName)"

# The launcher must stay ASCII with CRLF line ends (cmd.exe reads it in the console code page).
$bytes = [IO.File]::ReadAllBytes($bat)
if ($bytes | Where-Object { $_ -gt 127 }) { throw 'start-hoppin.bat has non-ASCII bytes' }
$text = [Text.Encoding]::ASCII.GetString($bytes)
if ($text -match "[^`r]`n") { throw 'start-hoppin.bat has LF-only line ends' }

# Start through the launcher. stdin from NUL so a `pause` cannot block.
$proc = Start-Process -FilePath 'cmd.exe' -ArgumentList "/c `"`"$bat`" $Port < nul`"" -PassThru -WindowStyle Hidden
try {
    $base = "http://127.0.0.1:$Port"
    $ok = $false
    for ($i = 0; $i -lt 60; $i++) {
        try { Invoke-RestMethod "$base/api/health" -TimeoutSec 2 | Out-Null; $ok = $true; break } catch { Start-Sleep -Milliseconds 500 }
    }
    if (-not $ok) { throw "Hoppin did not answer on port $Port" }

    $health = Invoke-RestMethod "$base/api/health"
    Write-Host "health: version $($health.version), ui $($health.ui)"
    if (-not $health.ui) { throw 'the web UI is not embedded in hoppin.exe' }

    $page = Invoke-WebRequest "$base/" -UseBasicParsing
    if ($page.Content -notmatch '<div id="app">') { throw 'index.html is not the web UI' }

    $name = [Uri]::EscapeDataString('売上明細表_202611.csv')
    $r = Invoke-RestMethod "$base/api/inspect?name=$name&lang=ja" -Method Post -InFile $Fixture -ContentType 'text/csv'
    Write-Host "inspect: $($r.encoding), $($r.rows) rows, period $($r.period)"
    if ($r.encoding -ne 'cp932') { throw "expected cp932, got $($r.encoding)" }
    if ($r.period -ne '202611') { throw "expected period 202611, got $($r.period)" }
    if ($r.headers[0] -ne '伝票番号') { throw "unexpected first header: $($r.headers[0])" }

    # A second launch on the same port must stop with exit status 3.
    $second = Start-Process -FilePath 'cmd.exe' -ArgumentList "/c `"`"$bat`" $Port < nul`"" -PassThru -Wait -WindowStyle Hidden
    if ($second.ExitCode -ne 3) { throw "second launch: expected exit 3, got $($second.ExitCode)" }
    Write-Host 'port in use: exit 3 as expected'
}
finally {
    Get-Process hoppin -ErrorAction SilentlyContinue | Stop-Process -Force
    if (-not $proc.HasExited) { $proc.Kill() }
}
Write-Host 'Windows zip smoke test passed'
