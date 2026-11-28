# Packs a release into target/package/: niinii_<version>_x86_64-pc-windows-msvc
# as a .7z and a -setup.exe installer, and the release notes in notes.md.
# Needs 7-Zip and NSIS.
#
#   pwsh build/package.ps1            # builds niinii first
#   pwsh build/package.ps1 -NoBuild   # packs target/release/niinii.exe as is
param([switch]$NoBuild)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Split-Path $PSScriptRoot)

$7z = 'C:\Program Files\7-Zip\7z.exe'
$makensis = 'C:\Program Files (x86)\NSIS\makensis.exe'
$target = 'x86_64-pc-windows-msvc'
$meta = cargo metadata --format-version 1 --locked | ConvertFrom-Json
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
    $sbcl = (& .\ichiran-cli.exe -e '(princ (lisp-implementation-version))') -replace ' .*', ''
    Pop-Location
} finally {
    $env:PATH = $path
}

Push-Location $stage
& $7z a -t7z $archive * | Out-Null
Pop-Location

# The installer carries the archive as a console self-extractor, which is
# 7-Zip's SFX module with the archive appended.
$sfx = Join-Path $out "$name-sfx.exe"
$stream = [IO.File]::Create($sfx)
try {
    foreach ($part in (Join-Path (Split-Path $7z) '7zCon.sfx'), $archive) {
        $in = [IO.File]::OpenRead($part)
        try { $in.CopyTo($stream) } finally { $in.Close() }
    }
} finally {
    $stream.Close()
}
& $makensis /V2 "/DVERSION=$version" "/DSFX=$sfx" "/DOUTFILE=$installer" build\niinii.nsi
Remove-Item $sfx

# The same figures 7-Zip reports when testing an archive: CRC is the sum of
# the files' CRCs.
$size = [uint64]0; $crc = [uint64]0; $files = 0; $folders = 0
$physical = [uint64]0; $headers = [uint64]0; $entry = @{}
foreach ($line in (& $7z l -slt $archive) + '') {
    if ($line -match '^Physical Size = (\d+)') { $physical = [uint64]$matches[1] }
    elseif ($line -match '^Headers Size = (\d+)') { $headers = [uint64]$matches[1] }
    elseif ($line -match '^(\w[\w ]*) = (.*)$') { $entry[$matches[1]] = $matches[2] }
    elseif ($line -eq '' -and $entry.Path) {
        if ($entry.Attributes -like 'D*') { $folders++ }
        elseif ($entry.ContainsKey('Size')) {
            $files++
            $size += [uint64]$entry.Size
            if ($entry.CRC) { $crc = ($crc + [Convert]::ToUInt64($entry.CRC, 16)) % ([uint64]1 -shl 32) }
        }
        $entry = @{}
    }
}
$n = { param($v) $v.ToString('N0', [cultureinfo]::InvariantCulture).Replace(',', ' ') }

$previous = git tag --list 'v*' --sort=-v:refname | Where-Object { $_ -ne "v$version" } | Select-Object -First 1
$ichiranDate = $ichiran.BaseName -replace '^ichiran-', ''
@"
**Full Changelog**: https://github.com/Netdex/niinii/compare/$previous...v$version

### Package
- niinii $version
- Ichiran $ichiranDate
- SBCL $sbcl
- PostgreSQL $postgres

``````
Size: $(& $n $size)
Packed Size: $(& $n ($physical - $headers))
Folders: $(& $n $folders)
Files: $(& $n $files)
CRC: $('{0:X8}' -f $crc)
``````
"@ | Set-Content -Encoding utf8 (Join-Path $out 'notes.md')

Write-Host $archive
Write-Host $installer
Write-Host (Join-Path $out 'notes.md')
