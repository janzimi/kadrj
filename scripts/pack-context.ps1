[CmdletBinding(PositionalBinding = $false)]
param(
    [Parameter(Mandatory = $true, Position = 0, ValueFromRemainingArguments = $true)]
    [string[]]$Paths,
    [string]$OutFile = "_context_bundle.txt",
    [int]$MaxLines = 5000,
    [int]$MaxKB = 250,
    [int]$Parts = 0,
    [switch]$NoLineNumbers,
    [switch]$Copy
)

$ErrorActionPreference = 'Stop'

if ($Parts -lt 0) {
    [Console]::Error.WriteLine("-Parts must be 0 (auto) or greater.")
    exit 1
}

$utf8NoBom = [System.Text.UTF8Encoding]::new($false)
$root = (Get-Location).ProviderPath
$rootPrefix = $root.TrimEnd('\', '/') + [System.IO.Path]::DirectorySeparatorChar

$rawOutPath = if ([System.IO.Path]::IsPathRooted($OutFile)) { $OutFile } else { Join-Path $root $OutFile }
$outFullPath = [System.IO.Path]::GetFullPath($rawOutPath)
$outDir = Split-Path -Parent $outFullPath
$baseName = [System.IO.Path]::GetFileNameWithoutExtension($outFullPath)
$ext = [System.IO.Path]::GetExtension($outFullPath)
$partFileRegex = "^$([regex]::Escape($baseName))_part\d+$([regex]::Escape($ext))$"

$excludedDirs = @('.git', 'target', '_local')
$excludedExts = @(
    '.svg', '.png', '.jpg', '.jpeg', '.webp', '.avif', '.heic',
    '.tif', '.tiff', '.ico', '.pdf', '.dll', '.so', '.exe',
    '.zip', '.xz', '.rej'
)
$excludedSuffixes = @('.tar.xz')

function Test-IsOutputBundle {
    param([System.IO.FileInfo]$File)
    if ($File.FullName.Equals($outFullPath, [System.StringComparison]::OrdinalIgnoreCase)) {
        return $true
    }
    if ($File.Name -like '_context_bundle*.txt') {
        return $true
    }
    if ($null -ne $File.DirectoryName -and
        $File.DirectoryName.Equals($outDir, [System.StringComparison]::OrdinalIgnoreCase) -and
        $File.Name -match $partFileRegex) {
        return $true
    }
    return $false
}

function Test-ShouldIncludeFile {
    param(
        [System.IO.FileInfo]$File,
        [bool]$ApplyFilters
    )
    if (Test-IsOutputBundle -File $File) {
        return $false
    }
    if (-not $ApplyFilters) {
        return $true
    }
    if ($excludedExts -contains $File.Extension.ToLowerInvariant()) {
        return $false
    }
    foreach ($suffix in $excludedSuffixes) {
        if ($File.Name.EndsWith($suffix, [System.StringComparison]::OrdinalIgnoreCase)) {
            return $false
        }
    }
    if ($File.Name.Equals('Cargo.lock', [System.StringComparison]::OrdinalIgnoreCase)) {
        return $false
    }
    return $true
}

function Add-DirectoryFiles {
    param(
        [string]$DirPath,
        [System.Collections.Generic.List[System.IO.FileInfo]]$TargetList
    )
    foreach ($file in @(Get-ChildItem -LiteralPath $DirPath -File -ErrorAction SilentlyContinue)) {
        if (Test-ShouldIncludeFile -File $file -ApplyFilters $true) {
            $TargetList.Add($file)
        }
    }
    foreach ($sub in @(Get-ChildItem -LiteralPath $DirPath -Directory -ErrorAction SilentlyContinue)) {
        if ($excludedDirs -contains $sub.Name.ToLowerInvariant()) {
            continue
        }
        Add-DirectoryFiles -DirPath $sub.FullName -TargetList $TargetList
    }
}

$collected = [System.Collections.Generic.List[System.IO.FileInfo]]::new()

foreach ($p in $Paths) {
    $resolved = @(Get-Item -Path $p -ErrorAction SilentlyContinue)
    if ($resolved.Count -eq 0) {
        Write-Warning "Path not found, skipped: $p"
        continue
    }
    $hasWildcard = [System.Management.Automation.WildcardPattern]::ContainsWildcardCharacters($p)
    foreach ($item in $resolved) {
        if ($item -is [System.IO.FileInfo]) {
            if (Test-ShouldIncludeFile -File $item -ApplyFilters $hasWildcard) {
                $collected.Add($item)
            }
        } elseif ($item -is [System.IO.DirectoryInfo]) {
            if ($hasWildcard -and ($excludedDirs -contains $item.Name.ToLowerInvariant())) {
                continue
            }
            Add-DirectoryFiles -DirPath $item.FullName -TargetList $collected
        }
    }
}

$seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
$uniqueList = [System.Collections.Generic.List[System.IO.FileInfo]]::new()
foreach ($f in $collected) {
    if ($seen.Add($f.FullName)) {
        $uniqueList.Add($f)
    }
}

if ($uniqueList.Count -eq 0) {
    [Console]::Error.WriteLine("No matching files found.")
    exit 1
}

$unique = @($uniqueList | Sort-Object FullName)

$entries = [System.Collections.Generic.List[object]]::new()
$totalLines = 0
foreach ($f in $unique) {
    if ($f.FullName.StartsWith($rootPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
        $rel = $f.FullName.Substring($rootPrefix.Length) -replace '\\', '/'
    } else {
        $rel = $f.FullName -replace '\\', '/'
    }
    $text = ([System.IO.File]::ReadAllText($f.FullName, $utf8NoBom) -replace "`r`n", "`n" -replace "`r", "`n").TrimEnd("`n")
    if ($text.Length -eq 0) {
        $fileLineCount = 0
        $block = "===== FILE: $rel (0 lines) =====`n`n"
    } else {
        $fileLines = $text -split "`n"
        $fileLineCount = $fileLines.Length
        if ($NoLineNumbers) {
            $body = $text
        } else {
            $padWidth = [math]::Max(3, $fileLineCount.ToString().Length)
            $lineSb = [System.Text.StringBuilder]::new($text.Length + ($fileLineCount * ($padWidth + 3)))
            for ($ln = 0; $ln -lt $fileLineCount; $ln++) {
                if ($ln -gt 0) {
                    [void]$lineSb.Append("`n")
                }
                [void]$lineSb.Append(($ln + 1).ToString().PadLeft($padWidth))
                [void]$lineSb.Append("| ")
                [void]$lineSb.Append($fileLines[$ln])
            }
            $body = $lineSb.ToString()
        }
        $block = "===== FILE: $rel ($fileLineCount lines) =====`n$body`n`n"
    }
    $lineCount = ($block -split "`n").Length - 1
    $byteCount = $utf8NoBom.GetByteCount($block)
    $totalLines += $lineCount
    $entries.Add([pscustomobject]@{
        Text  = $block
        Lines = $lineCount
        Bytes = $byteCount
    })
}

$chunks = [System.Collections.Generic.List[object]]::new()

if ($Parts -eq 1 -or ($Parts -gt 1 -and $entries.Count -eq 1)) {
    $sb = [System.Text.StringBuilder]::new()
    $curBytes = 0
    foreach ($e in $entries) {
        [void]$sb.Append($e.Text)
        $curBytes += $e.Bytes
    }
    $chunks.Add([pscustomobject]@{
        Text  = $sb.ToString()
        Files = $entries.Count
        Lines = $totalLines
        Bytes = $curBytes
    })
} elseif ($Parts -gt 1) {
    $targetParts = [math]::Min($Parts, $entries.Count)
    $remLines = $totalLines
    $remParts = $targetParts
    $sb = [System.Text.StringBuilder]::new()
    $curFiles = 0
    $curLines = 0
    $curBytes = 0

    for ($i = 0; $i -lt $entries.Count; $i++) {
        $e = $entries[$i]
        $filesLeftAfter = $entries.Count - $i - 1
        if ($curFiles -gt 0 -and $remParts -gt 1) {
            $ideal = [double]$remLines / $remParts
            $mustSplit = ($filesLeftAfter + 1) -lt $remParts
            $betterToSplit = ([math]::Abs(($curLines + $e.Lines) - $ideal) -gt [math]::Abs($curLines - $ideal))
            if ($mustSplit -or $betterToSplit) {
                $chunks.Add([pscustomobject]@{ Text = $sb.ToString(); Files = $curFiles; Lines = $curLines; Bytes = $curBytes })
                $remLines -= $curLines
                $remParts--
                $sb = [System.Text.StringBuilder]::new()
                $curFiles = 0
                $curLines = 0
                $curBytes = 0
            }
        }
        [void]$sb.Append($e.Text)
        $curFiles++
        $curLines += $e.Lines
        $curBytes += $e.Bytes
    }
    if ($curFiles -gt 0) {
        $chunks.Add([pscustomobject]@{ Text = $sb.ToString(); Files = $curFiles; Lines = $curLines; Bytes = $curBytes })
    }
} else {
    $maxBytes = if ($MaxKB -gt 0) { $MaxKB * 1024 } else { 0 }
    $sb = [System.Text.StringBuilder]::new()
    $curFiles = 0
    $curLines = 0
    $curBytes = 0

    foreach ($e in $entries) {
        $overLines = ($MaxLines -gt 0) -and (($curLines + $e.Lines) -gt $MaxLines)
        $overBytes = ($maxBytes -gt 0) -and (($curBytes + $e.Bytes) -gt $maxBytes)
        if ($curFiles -gt 0 -and ($overLines -or $overBytes)) {
            $chunks.Add([pscustomobject]@{ Text = $sb.ToString(); Files = $curFiles; Lines = $curLines; Bytes = $curBytes })
            $sb = [System.Text.StringBuilder]::new()
            $curFiles = 0
            $curLines = 0
            $curBytes = 0
        }
        [void]$sb.Append($e.Text)
        $curFiles++
        $curLines += $e.Lines
        $curBytes += $e.Bytes
    }
    if ($curFiles -gt 0) {
        $chunks.Add([pscustomobject]@{ Text = $sb.ToString(); Files = $curFiles; Lines = $curLines; Bytes = $curBytes })
    }
}

if (-not (Test-Path -LiteralPath $outDir -PathType Container)) {
    [void](New-Item -ItemType Directory -Path $outDir -Force)
}

Get-ChildItem -LiteralPath $outDir -File -ErrorAction SilentlyContinue | Where-Object {
    $_.Name -match $partFileRegex
} | Remove-Item -Force

if ($chunks.Count -eq 1) {
    $chunk = $chunks[0]
    [System.IO.File]::WriteAllText($outFullPath, $chunk.Text, $utf8NoBom)
    if ($Copy) { Set-Clipboard -Value $chunk.Text }
    $kb = [math]::Round($chunk.Bytes / 1024.0, 1)
    Write-Host "Context packed ($($chunk.Files) files, $($chunk.Lines) lines, $kb KB) -> $OutFile" -ForegroundColor Green
} else {
    if (Test-Path -LiteralPath $outFullPath -PathType Leaf) {
        Remove-Item -LiteralPath $outFullPath -Force
    }
    for ($idx = 0; $idx -lt $chunks.Count; $idx++) {
        $chunk = $chunks[$idx]
        $partName = "${baseName}_part$($idx + 1)${ext}"
        $partPath = Join-Path $outDir $partName
        [System.IO.File]::WriteAllText($partPath, $chunk.Text, $utf8NoBom)
        $kb = [math]::Round($chunk.Bytes / 1024.0, 1)
        Write-Host "Context part $($idx + 1)/$($chunks.Count) ($($chunk.Files) files, $($chunk.Lines) lines, $kb KB) -> $partName" -ForegroundColor Green
    }
    if ($Copy) {
        Write-Warning "Clipboard copy (-Copy) is skipped for multi-part output."
    }
}
