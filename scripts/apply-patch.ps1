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

$patchLines = @($lines[$start..$end])
$clean = ($patchLines -join "`n") + "`n"
if ($clean -notmatch '(?m)^(diff --git |---[ \t])') {
    [Console]::Error.WriteLine("Clipboard does not contain a unified diff.")
    exit 1
}

$utf8NoBom = [System.Text.UTF8Encoding]::new($false)
$root = (Get-Location).ProviderPath
$rootPrefix = $root.TrimEnd('\', '/') + [System.IO.Path]::DirectorySeparatorChar

function Test-HasEmoji {
    param([string]$Text)
    foreach ($ch in $Text.ToCharArray()) {
        if ([char]::IsSurrogate($ch)) {
            return $true
        }
        $codePoint = [int][char]$ch
        if (($codePoint -ge 0x2600 -and $codePoint -le 0x27BF) -or $codePoint -eq 0xFE0F) {
            return $true
        }
    }
    return $false
}

function Get-FileLineCount {
    param([string]$RelativePath)
    $fsPath = Join-Path $root ($RelativePath -replace '/', [System.IO.Path]::DirectorySeparatorChar)
    if (-not (Test-Path -LiteralPath $fsPath -PathType Leaf)) {
        return -1
    }
    $content = ([System.IO.File]::ReadAllText($fsPath, $utf8NoBom) -replace "`r`n", "`n" -replace "`r", "`n").TrimEnd("`n")
    if ($content.Length -eq 0) {
        return 0
    }
    return ($content -split "`n").Length
}

function Get-RejSnapshot {
    $map = @{}
    $files = @(Get-ChildItem -Recurse -File -Filter '*.rej' -ErrorAction SilentlyContinue | Where-Object {
        $relPath = if ($_.FullName.StartsWith($rootPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
            $_.FullName.Substring($rootPrefix.Length)
        } else {
            $_.FullName
        }
        $relPath -notmatch '(^|\\|/)(\.git|target)(\\|/)'
    })
    foreach ($f in $files) {
        $map[$f.FullName] = $f.LastWriteTimeUtc.Ticks
    }
    return $map
}

function Invoke-PatchPreflight {
    param([string[]]$Lines)

    $errors = [System.Collections.Generic.List[string]]::new()
    $warnings = [System.Collections.Generic.List[string]]::new()
    $lineCache = @{}

    $curFile = $null
    $isNewFile = $false
    $inHunk = $false
    $hunkHeader = ""
    $hunkOldStart = 0
    $hunkOldCount = 0
    $hunkTrailingCtx = 0
    $hunkHasChange = $false

    function Complete-Hunk {
        if (-not $script:pfInHunk) {
            return
        }
        if (-not $script:pfIsNewFile -and $null -ne $script:pfCurFile -and $script:pfHunkOldCount -gt 0) {
            $actual = $script:pfLineCache[$script:pfCurFile]
            if ($actual -ge 0) {
                $oldEnd = $script:pfHunkOldStart + $script:pfHunkOldCount - 1
                if ($oldEnd -lt $actual -and $script:pfHunkHasChange -and $script:pfHunkTrailingCtx -eq 0) {
                    $script:pfWarnings.Add("Hunk in '$($script:pfCurFile)' ($($script:pfHunkHeader)) has 0 trailing context lines before EOF (line $oldEnd of $actual). git apply may treat it as EOF and fail.")
                }
            }
        }
        $script:pfInHunk = $false
    }

    $script:pfCurFile = $null
    $script:pfIsNewFile = $false
    $script:pfInHunk = $false
    $script:pfHunkHeader = ""
    $script:pfHunkOldStart = 0
    $script:pfHunkOldCount = 0
    $script:pfHunkTrailingCtx = 0
    $script:pfHunkHasChange = $false
    $script:pfLineCache = $lineCache
    $script:pfWarnings = $warnings

    for ($i = 0; $i -lt $Lines.Length; $i++) {
        $line = $Lines[$i]
        $lineNo = $i + 1

        if ($line -match '^diff --git ') {
            Complete-Hunk
            $script:pfCurFile = $null
            $script:pfIsNewFile = $false
            continue
        }
        if ($line -match '^---[ \t]+(.+)$') {
            Complete-Hunk
            $srcPath = $Matches[1].Trim() -replace "`t.*$", ""
            if ($srcPath -eq '/dev/null') {
                $script:pfIsNewFile = $true
                $script:pfCurFile = $null
            } else {
                $script:pfIsNewFile = $false
                if ($srcPath.StartsWith('a/')) {
                    $srcPath = $srcPath.Substring(2)
                }
                $script:pfCurFile = $srcPath
                if (-not $script:pfLineCache.ContainsKey($srcPath)) {
                    $script:pfLineCache[$srcPath] = Get-FileLineCount -RelativePath $srcPath
                }
            }
            continue
        }
        if ($line -match '^\+\+\+[ \t]+') {
            continue
        }
        if ($line -match '^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@') {
            Complete-Hunk
            $script:pfInHunk = $true
            $script:pfHunkHeader = $Matches[0]
            $script:pfHunkOldStart = [int]$Matches[1]
            $script:pfHunkOldCount = if ([string]::IsNullOrEmpty($Matches[2])) { 1 } else { [int]$Matches[2] }
            $script:pfHunkTrailingCtx = 0
            $script:pfHunkHasChange = $false

            if (-not $script:pfIsNewFile -and $null -ne $script:pfCurFile) {
                $actual = $script:pfLineCache[$script:pfCurFile]
                if ($actual -ge 0) {
                    $oldEnd = if ($script:pfHunkOldCount -eq 0) { $script:pfHunkOldStart } else { $script:pfHunkOldStart + $script:pfHunkOldCount - 1 }
                    if (($script:pfHunkOldCount -gt 0 -and $oldEnd -gt $actual) -or $script:pfHunkOldStart -gt ($actual + 1)) {
                        $errors.Add("Diff line ${lineNo}: '$($script:pfCurFile)' has $actual lines, but $($script:pfHunkHeader) reaches line $oldEnd (past EOF).")
                    }
                }
            }
            continue
        }

        if ($script:pfInHunk) {
            if ($line.StartsWith('+') -and (Test-HasEmoji -Text $line)) {
                $errors.Add("Diff line ${lineNo}: emoji character detected in added line (emoji are prohibited in KadrJ).")
            }
            if ($line -match '^[+\- ][ ]*\d+\| ') {
                $errors.Add("Diff line ${lineNo}: bundle line-number prefix ('N| ') leaked into diff content.")
            }
            if ($line.StartsWith(' ')) {
                $script:pfHunkTrailingCtx++
            } elseif ($line.StartsWith('+') -or $line.StartsWith('-')) {
                $script:pfHunkHasChange = $true
                $script:pfHunkTrailingCtx = 0
            }
        }
    }
    Complete-Hunk

    foreach ($w in $warnings) {
        Write-Warning $w
    }
    if ($errors.Count -gt 0) {
        foreach ($err in $errors) {
            [Console]::Error.WriteLine("Pre-flight error: $err")
        }
        return $false
    }
    return $true
}

if (-not (Invoke-PatchPreflight -Lines $patchLines)) {
    exit 1
}

$beforeRej = if (-not $Check) { Get-RejSnapshot } else { @{} }
$tmp = [System.IO.Path]::GetTempFileName()

try {
    [System.IO.File]::WriteAllText($tmp, $clean, $utf8NoBom)

    $gitArgs = @('apply', '--recount', '--ignore-whitespace', '--whitespace=nowarn')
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
        $afterRej = Get-RejSnapshot
        $newRej = @($afterRej.Keys | Where-Object {
            (-not $beforeRej.ContainsKey($_)) -or ($afterRej[$_] -gt $beforeRej[$_])
        } | Sort-Object)
        if ($newRej.Count -gt 0) {
            Write-Warning "Some hunks were rejected (.rej):"
            $newRej | ForEach-Object { Write-Host "  $_" -ForegroundColor Yellow }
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
