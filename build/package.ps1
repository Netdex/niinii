# Packs a release into target/package/: niinii_<version>_x86_64-pc-windows-msvc
# as a -setup.exe installer and a portable .7z, and the release notes in notes.md.
# Needs 7-Zip and Inno Setup.
#
#   pwsh build/package.ps1            # builds niinii first
#   pwsh build/package.ps1 -NoBuild   # packs target/release/niinii.exe as is
param([switch]$NoBuild)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Split-Path $PSScriptRoot)

$7z = 'C:\Program Files\7-Zip\7z.exe'
$inno = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
    'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
    'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*' -ErrorAction SilentlyContinue |
    Where-Object DisplayName -like 'Inno Setup*' | Select-Object -First 1
if (-not $inno) { throw 'Inno Setup is not installed' }
$iscc = Join-Path $inno.InstallLocation 'ISCC.exe'
$target = 'x86_64-pc-windows-msvc'
$meta = cargo metadata --format-version 1 --locked --no-deps | ConvertFrom-Json
$version = ($meta.packages | Where-Object name -eq 'niinii').version
$name = "niinii_${version}_$target"
$out = Join-Path (Get-Location) 'target\package'
$stage = Join-Path $out $name
$archive = Join-Path $out "$name.7z"
$installer = Join-Path $out "$name-setup.exe"

if (-not $NoBuild) {
    cargo build --release --locked -p niinii
}

Remove-Item -Recurse -Force $stage, $archive, $installer -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
$ichiran = Get-ChildItem build\ichiran-*.7z | Sort-Object Name | Select-Object -Last 1
& $7z x "-o$stage" $ichiran.FullName | Out-Null
Copy-Item target\release\niinii.exe, LICENSE, NOTICE, README.md $stage

# Versions for the notes, read from the binaries with a bare PATH so nothing
# from a development shell is picked up.
$path = $env:PATH
$env:PATH = 'C:\Windows\System32;C:\Windows;C:\Windows\System32\Wbem'
try {
    $postgres = (& "$stage\data\pgsql\bin\postgres.exe" --version) -replace '^.*\) ', ''
    Push-Location "$stage\data"
    # -e also prints the form's value on a second line.
    $sbcl = & .\ichiran-cli.exe -e '(princ (lisp-implementation-version))' | Select-Object -First 1
    Pop-Location
} finally {
    $env:PATH = $path
}

Push-Location $stage
& $7z a -t7z $archive * | Out-Null
Pop-Location
& $iscc /Q "/DVersion=$version" "/DStage=$stage" "/DOutDir=$out" "/DOutName=$name-setup" `
    "/DThreads=$([Environment]::ProcessorCount)" build\niinii.iss

$previous = git tag --list 'v*' --sort=-v:refname | Where-Object { $_ -ne "v$version" } | Select-Object -First 1
@"
**Full Changelog**: https://github.com/Netdex/niinii/compare/$previous...v$version

### Download
- Installer: ``$name-setup.exe``
- Portable: ``$name.7z``

### Package
- niinii $version
- Ichiran $($ichiran.BaseName -replace '^ichiran-', '')
- SBCL $sbcl
- PostgreSQL $postgres
"@ | Set-Content -Encoding utf8 (Join-Path $out 'notes.md')

Write-Host $archive
Write-Host $installer
Write-Host (Join-Path $out 'notes.md')
