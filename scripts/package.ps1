# Builds the Armorium installer for Windows:
#   dist\Armorium-Setup-<version>-x64.exe  and  dist\SHA256SUMS.txt
#
# Run from the repository root (no Administrator rights needed):
#   powershell -ExecutionPolicy Bypass -File scripts\package.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\package.ps1 -Profile release   # quicker build
#
# The release workflow (.github/workflows/release.yml) runs the same.

param([string]$Profile = "dist")
$ErrorActionPreference = "Stop"

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
Write-Host "Armorium $version, profile $Profile"

$ErrorActionPreference = "Continue"
cargo build --profile $Profile -p armorium-gui -p armorium-cli -p armorium-apo -p armorium-installer
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
$ErrorActionPreference = "Stop"

$t = "target\$Profile"
New-Item -ItemType Directory -Force dist | Out-Null
$name = "Armorium-Setup-$version-x64.exe"
$out = "dist\$name"
& "$t\armorium-pack.exe" --installer "$t\armorium-installer.exe" --version $version $out `
    "$t\armorium-gui.exe" "$t\armorium.exe" "$t\armorium_apo.dll" LICENSE
if ($LASTEXITCODE -ne 0) { throw "packing failed" }

$hash = (Get-FileHash -Algorithm SHA256 $out).Hash.ToLower()
# "<hash>  <file>" like sha256sum; the updater checks the download with it.
[IO.File]::WriteAllText((Join-Path (Get-Location) "dist\SHA256SUMS.txt"), "$hash  $name`n")
Write-Host "$out"
Write-Host "SHA256 $hash"
