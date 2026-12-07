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

# The licences of everything built into the app (cargo-about, see
# about.toml), then the texts cargo-about can't add itself: Slint's
# Royalty-free License (from the Slint crate on this PC) and the fonts' OFL.
$files = @("$t\armorium-gui.exe", "$t\armorium.exe", "$t\armorium_apo.dll", "LICENSE")
$third = "$t\THIRD-PARTY-LICENSES.txt"
if (Get-Command cargo-about -ErrorAction SilentlyContinue) {
    $ErrorActionPreference = "Continue"
    cargo about generate --workspace about.hbs -o $third
    if ($LASTEXITCODE -ne 0) { throw "cargo about failed" }
    $meta = cargo metadata --format-version 1 | ConvertFrom-Json
    $ErrorActionPreference = "Stop"
    $slint = $meta.packages | Where-Object { $_.name -eq "slint" } | Select-Object -First 1
    $extra = @(
        (Join-Path (Split-Path $slint.manifest_path) "LICENSES\LicenseRef-Slint-Royalty-free-2.0.md"),
        "crates\armorium-gui\ui\fonts\OFL-Tektur.txt",
        "crates\armorium-gui\ui\fonts\OFL-Onest.txt"
    )
    $line = "=" * 80
    foreach ($f in $extra) {
        $text = [IO.File]::ReadAllText((Resolve-Path $f))
        [IO.File]::AppendAllText((Resolve-Path $third), "$line`n$(Split-Path -Leaf $f)`n$line`n`n$text`n")
    }
    $files += $third
} elseif ($Profile -eq "dist") {
    throw "cargo-about is needed for a release build: cargo install cargo-about --locked --features cli"
} else {
    Write-Warning "cargo-about is not installed: the installer has no THIRD-PARTY-LICENSES.txt"
}
$name = "Armorium-Setup-$version-x64.exe"
$out = "dist\$name"
& "$t\armorium-pack.exe" --installer "$t\armorium-installer.exe" --version $version $out @files
if ($LASTEXITCODE -ne 0) { throw "packing failed" }

if (Test-Path $third) { Copy-Item $third dist\ }
$hash = (Get-FileHash -Algorithm SHA256 $out).Hash.ToLower()
# "<hash>  <file>" like sha256sum; the updater checks the download with it.
[IO.File]::WriteAllText((Join-Path (Get-Location) "dist\SHA256SUMS.txt"), "$hash  $name`n")
Write-Host "$out"
Write-Host "SHA256 $hash"
