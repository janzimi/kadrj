param(
    [Parameter(Mandatory = $true, Position = 0, ValueFromRemainingArguments = $true)]
    [string[]]$Paths,
    [string]$OutFile = "_context_bundle.txt",
    [switch]$Copy
)

$ErrorActionPreference = 'Stop'
$utf8NoBom = [System.Text.UTF8Encoding]::new($false)
$sb = [System.Text.StringBuilder]::new()

$files = foreach ($p in $Paths) {
    if (Test-Path $p -PathType Leaf) {
        Get-Item $p
    } elseif (Test-Path $p -PathType Container) {
        Get-ChildItem -Path $p -Recurse -File | Where-Object {
            $_.Extension -notin @('.svg', '.png', '.ico', '.webp', '.dll', '.exe', '.rej') -and
            $_.Name -ne 'Cargo.lock'
        }
    }
}

$root = (Get-Location).Path
$unique = @($files | Sort-Object FullName -Unique)
foreach ($f in $unique) {
    $rel = $f.FullName.Substring($root.Length).TrimStart('\', '/') -replace '\\', '/'
    [void]$sb.AppendLine("===== FILE: $rel =====")
    $text = [System.IO.File]::ReadAllText($f.FullName, $utf8NoBom) -replace "`r`n", "`n"
    [void]$sb.AppendLine($text.TrimEnd("`n"))
    [void]$sb.AppendLine("")
}

$result = $sb.ToString()
[System.IO.File]::WriteAllText((Join-Path $root $OutFile), $result, $utf8NoBom)
if ($Copy) { Set-Clipboard -Value $result }
Write-Host "Context packed ($($unique.Count) files) -> $OutFile" -ForegroundColor Green
