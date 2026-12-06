$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$htmlPath = Join-Path $repoRoot "docs\manual.html"
$pdfPath = Join-Path $repoRoot "docs\MuzJetter-User-Manual.pdf"

if (-not (Test-Path $htmlPath)) {
    throw "Manual HTML not found at $htmlPath"
}

$browserCandidates = @(
    "C:\Program Files\Google\Chrome\Application\chrome.exe",
    "C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
    "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    "C:\Program Files\Microsoft\Edge\Application\msedge.exe"
)

$browser = $browserCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $browser) {
    $cmd = Get-Command chrome, msedge -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($cmd) {
        $browser = $cmd.Source
    }
}
if (-not $browser) {
    throw "Neither Google Chrome nor Microsoft Edge was found to render the PDF manual."
}

$htmlUri = ([System.Uri]$htmlPath).AbsoluteUri
Write-Host "Building PDF manual using: $browser"
Write-Host "Source: $htmlUri"
Write-Host "Output: $pdfPath"

$proc = Start-Process -FilePath $browser `
    -ArgumentList @(
        "--headless",
        "--disable-gpu",
        "--no-pdf-header-footer",
        "--allow-file-access-from-files",
        "--print-to-pdf=$pdfPath",
        $htmlUri
    ) `
    -Wait -PassThru -NoNewWindow

if ($proc.ExitCode -ne 0) {
    throw "Browser exited with code $($proc.ExitCode) while generating PDF."
}

if (-not (Test-Path $pdfPath)) {
    throw "PDF was not created at $pdfPath"
}

$info = Get-Item $pdfPath
if ($info.Length -lt 10000) {
    throw "Generated PDF looks unexpectedly small ($($info.Length) bytes)."
}

Write-Host "Successfully built $pdfPath ($([Math]::Round($info.Length / 1024.0, 1)) KB)"
