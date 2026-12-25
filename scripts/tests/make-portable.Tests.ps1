#Requires -Version 7
# Builds the Relay folder into a temp dir and checks what is in it.
#   pwsh scripts/tests/make-portable.Tests.ps1
$ErrorActionPreference = "Stop"
$out = Join-Path ([IO.Path]::GetTempPath()) "relay test $(Get-Random)"
try {
    $bin = if ($env:RELAY_TEST_BINDIR) { $env:RELAY_TEST_BINDIR } else { "$PSScriptRoot\..\..\target\release" }
    & "$PSScriptRoot\..\make-portable.ps1" -OutDir $out -BinDir $bin -Zip
    $dir = Join-Path $out "Relay"
    $fail = @()
    foreach ($f in "Relay.exe", "README.txt", "LICENSE-APACHE", "LICENSE-MIT", "THIRD_PARTY.txt") {
        if (-not (Test-Path (Join-Path $dir $f))) { $fail += "missing $f" }
    }
    if (-not (Test-Path (Join-Path $dir "data") -PathType Container)) { $fail += "missing data folder" }
    $zip = (Get-ChildItem $out -Filter "Relay-*-windows-x64-portable.zip" | Select-Object -First 1).FullName
    if (-not $zip) { $fail += "missing Relay-<version>-windows-x64-portable.zip" } else {
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $archive = [IO.Compression.ZipFile]::OpenRead($zip)
        try {
            $names = $archive.Entries | ForEach-Object { $_.FullName }
        } finally {
            $archive.Dispose()
        }
        foreach ($n in "Relay/Relay.exe", "Relay/LICENSE-APACHE", "Relay/LICENSE-MIT", "Relay/THIRD_PARTY.txt") {
            if ($names -notcontains $n) { $fail += "zip lacks $n" }
        }
    }
    if ($fail) { $fail | ForEach-Object { Write-Error $_ -ErrorAction Continue }; exit 1 }
    "OK: $dir"
} finally {
    try { if (Test-Path $out) { Remove-Item -Recurse -Force $out } } catch { Write-Warning "left $out behind: $_" }
}
