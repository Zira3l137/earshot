# Packs target/release/earshot.exe into dist/ for a GitHub release:
# a zip with the exe and README, the bare exe, and SHA-256 checksums.
param([Parameter(Mandatory)] [string] $Label)

$ErrorActionPreference = "Stop"
$name = "Earshot-$Label-windows-x64"

Remove-Item dist -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory "dist/$name" | Out-Null
Copy-Item target/release/earshot.exe "dist/$name/Earshot.exe"
Copy-Item README.md "dist/$name/"
Compress-Archive -Path "dist/$name/*" -DestinationPath "dist/$name.zip"
Copy-Item target/release/earshot.exe "dist/$name.exe"
Remove-Item "dist/$name" -Recurse

$files = Get-ChildItem dist -File
$files |
    Get-FileHash -Algorithm SHA256 |
    ForEach-Object { "$($_.Hash.ToLower())  $(Split-Path $_.Path -Leaf)" } |
    Set-Content dist/SHA256SUMS.txt
Get-Content dist/SHA256SUMS.txt
