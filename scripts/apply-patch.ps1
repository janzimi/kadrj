param(
    [switch]$Check
)

$ErrorActionPreference = 'Stop'
$raw = Get-Clipboard -Raw
if ([string]::IsNullOrWhiteSpace($raw)) {
    Write-Error "Clipboard is empty."
    exit 1
}

$fence = ([char]96).ToString() * 3
$lines = ($raw -replace "`r`n", "`n" -replace "`r", "`n") -split "`n"
$start = 0
$end = $lines.Length - 1
while ($start -le $end -and [string]::IsNullOrWhiteSpace($lines[$start])) { $start++ }
if ($start -le $end -and $lines[$start].TrimStart().StartsWith($fence)) { $start++ }
while ($end -ge $start -and [string]::IsNullOrWhiteSpace($lines[$end])) { $end-- }
if ($end -ge $start -and $lines[$end].Trim() -eq $fence) { $end-- }

if ($start -gt $end) {
    Write-Error "No unified diff found in clipboard."
    exit 1
}

$clean = ($lines[$start..$end] -join "`n") + "`n"
$tmp = [System.IO.Path]::GetTempFileName()
$utf8NoBom = [System.Text.UTF8Encoding]::new($false)

try {
    [System.IO.File]::WriteAllText($tmp, $clean, $utf8NoBom)
    $gitArgs = @('apply', '--recount', '--ignore-whitespace', '--whitespace=fix')
    if ($Check) {
        $gitArgs += '--check'
    } else {
        $gitArgs += '--reject'
    }
    $gitArgs += $tmp

    & git @gitArgs
    $code = $LASTEXITCODE

    $rejFiles = Get-ChildItem -Recurse -Filter '*.rej' -ErrorAction SilentlyContinue
    if ($rejFiles) {
        Write-Warning "Some hunks were rejected (.rej):"
        $rejFiles | ForEach-Object { Write-Host "  $($_.FullName)" -ForegroundColor Yellow }
    }

    if ($code -ne 0) {
        exit $code
    }

    if ($Check) {
        Write-Host "Dry run (--check) passed with no conflicts." -ForegroundColor Green
    } else {
        Write-Host "Patch applied. Modified files:" -ForegroundColor Green
        git status --short
    }
}
finally {
    Remove-Item $tmp -Force -ErrorAction SilentlyContinue
}
