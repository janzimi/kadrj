[CmdletBinding()]
param(
    [switch]$Check
)

$ErrorActionPreference = 'Stop'

$raw = Get-Clipboard -Raw
if ([string]::IsNullOrWhiteSpace($raw)) {
    [Console]::Error.WriteLine("Clipboard is empty.")
    exit 1
}

$tick = [char]96
$openBacktickPattern = "^([ \t]*)(${tick}{3,})[^${tick}]*$"
$openTildePattern = "^([ \t]*)(~{3,}).*$"

$lines = ($raw -replace "`r`n", "`n" -replace "`r", "`n") -split "`n"
$start = 0
$end = $lines.Length - 1
$openIndent = ""
$openedFence = $null

while ($start -le $end -and [string]::IsNullOrWhiteSpace($lines[$start])) {
    $start++
}
if ($start -le $end) {
    if ($lines[$start] -match $openBacktickPattern -or $lines[$start] -match $openTildePattern) {
        $openIndent = $Matches[1]
        $openedFence = $Matches[2]
        $start++
    }
}

while ($end -ge $start -and [string]::IsNullOrWhiteSpace($lines[$end])) {
    $end--
}
if ($null -ne $openedFence -and $end -ge $start) {
    $fenceChar = [regex]::Escape($openedFence.Substring(0, 1))
    $minLen = $openedFence.Length
    $closeFencePattern = "^$([regex]::Escape($openIndent))${fenceChar}{$minLen,}[ \t]*$"
    if ($lines[$end] -match $closeFencePattern) {
        $end--
    }
}

if ($start -gt $end) {
    [Console]::Error.WriteLine("No unified diff found in clipboard.")
    exit 1
}

$clean = ($lines[$start..$end] -join "`n") + "`n"
if ($clean -notmatch '(?m)^(diff --git |---[ \t])') {
    [Console]::Error.WriteLine("Clipboard does not contain a unified diff.")
    exit 1
}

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

    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & git @gitArgs
        $code = $LASTEXITCODE
    }
    finally {
        $ErrorActionPreference = $prevEap
    }

    if (-not $Check -and $code -ne 0) {
        $root = (Get-Location).ProviderPath
        $rootPrefix = $root.TrimEnd('\', '/') + [System.IO.Path]::DirectorySeparatorChar
        $rejFiles = @(Get-ChildItem -Recurse -File -Filter '*.rej' -ErrorAction SilentlyContinue | Where-Object {
            $relPath = if ($_.FullName.StartsWith($rootPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
                $_.FullName.Substring($rootPrefix.Length)
            } else {
                $_.FullName
            }
            $relPath -notmatch '(^|\\|/)(\.git|target)(\\|/)'
        })
        if ($rejFiles.Count -gt 0) {
            Write-Warning "Some hunks were rejected (.rej):"
            $rejFiles | ForEach-Object { Write-Host "  $($_.FullName)" -ForegroundColor Yellow }
        }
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
