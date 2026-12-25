# Builds the portable Relay folder and zip (no installer, no admin except the one
# UAC prompt the camera setup raises on first use).
#
#   cargo build --release -p pb-camera-source
#   $env:PB_CAMERA_DLL = "$PWD\target\release\pb_camera_source.dll"; cargo build --release -p pb-tray
#   (Relay.exe carries the camera DLL inside; no DLL file ships beside it.)
#   (THIRD_PARTY.txt is made here, so python and cargo must be on PATH.)
#   pwsh scripts/make-portable.ps1 -Zip              # -> dist\Relay, dist\Relay-<version>-windows-x64-portable.zip
param([string]$OutDir = "$PSScriptRoot\..\dist", [string]$BinDir = "$PSScriptRoot\..\target\release", [switch]$Zip)
$ErrorActionPreference = "Stop"
foreach ($f in "pb-tray.exe") {
    if (-not (Test-Path "$BinDir\$f")) { throw "$f not found in $BinDir (build it first, see the top of this script)" }
}
New-Item -ItemType Directory -Force $OutDir | Out-Null
$dir = Join-Path (Resolve-Path $OutDir) "Relay"
if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
# A data folder beside the exe is what makes it portable: pairing, settings and logs stay in it.
New-Item -ItemType Directory -Force "$dir\data" | Out-Null
Copy-Item "$BinDir\pb-tray.exe" "$dir\Relay.exe"
# No relay-cli.exe: the command-line tool is for development and tests, not users.
Copy-Item "$PSScriptRoot\..\packaging\portable\README.txt" "$dir\README.txt"
Copy-Item "$PSScriptRoot\..\License\LICENSE-APACHE", "$PSScriptRoot\..\License\LICENSE-MIT" $dir
# A package without the third-party licences must not be built.
python "$PSScriptRoot\gen-notice.py" --licenses "$dir\THIRD_PARTY.txt"
if ($LASTEXITCODE -ne 0 -or -not (Test-Path "$dir\THIRD_PARTY.txt")) { throw "THIRD_PARTY.txt was not made" }
if ($Zip) {
    $version = (Select-String -Path "$PSScriptRoot\..\Cargo.toml" -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
    $zipPath = Join-Path (Split-Path $dir) "Relay-$version-windows-x64-portable.zip"
    if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
    Compress-Archive -LiteralPath $dir -DestinationPath $zipPath
    "Zipped $zipPath"
}
"Built $dir"
