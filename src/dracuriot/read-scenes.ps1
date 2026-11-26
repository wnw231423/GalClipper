param([Parameter(Mandatory)][string]$Game, [Parameter(Mandatory)][string]$Work)
$ErrorActionPreference = 'Stop'
$reader = Join-Path $Work reader
$null = [Reflection.Assembly]::LoadFrom("$reader/GameRes.dll")
$null = [Reflection.Assembly]::LoadFrom("$reader/ArcFormats.dll")
$profileData = Get-Content -LiteralPath "$Work/profile.json" -Raw | ConvertFrom-Json
$scheme = New-Object GameRes.Formats.KiriKiri.CxScheme
$scheme.Mask = $profileData.m_mask
$scheme.Offset = $profileData.m_offset
foreach ($field in 'PrologOrder','OddBranchOrder','EvenBranchOrder','ControlBlock') {
    $scheme.$field = $profileData.$field
}
$format = [GameRes.Formats.KiriKiri.HxCrypt]::new($scheme)
$format.FilterKey = [uint64]$profileData.FilterKey
$format.RandomType = $profileData.RandomType
$format.NamesFile = 'dracu-scenes.lst'
$format.IndexKeyDict = New-Object 'System.Collections.Generic.Dictionary[string,GameRes.Formats.KiriKiri.HxIndexKey]'
foreach ($item in $profileData.IndexKeyDict.PSObject.Properties) {
    $key = New-Object GameRes.Formats.KiriKiri.HxIndexKey
    $key.Key1 = $item.Value.Key1
    $key.Key2 = $item.Value.Key2
    $format.IndexKeyDict.Add($item.Name, $key)
}
[GameRes.FormatCatalog]::Instance.add_ParametersRequest({ param($sender, $request)
    $options = New-Object GameRes.Formats.KiriKiri.Xp3Options
    $options.Scheme = $format
    $request.Options = $options
    $request.InputResult = $true
})

# This build has a small UTF-16 dictionary of script names and labels in
# each scenario-bearing archive. Cross-check it against the resolved names.
function Get-SceneManifest($archive, $entry) {
    if ($entry.UnpackedSize -lt 24 -or $entry.UnpackedSize -gt 65536) { return }
    $stream = $archive.OpenEntry($entry)
    try {
        $reader = [IO.BinaryReader]::new($stream)
        $prefix = $reader.ReadBytes(20)
        if (![Text.Encoding]::Unicode.GetString($prefix).EndsWith('(const)%[')) { return }
        $body = [Text.Encoding]::Unicode.GetString($reader.ReadBytes(65536))
        foreach ($match in [regex]::Matches($body, '(?m)^ "([^"]+\.(?:ks|txt))"=>\(const\)%\[')) {
            $match.Groups[1].Value + '.scn'
        }
    } finally { $stream.Dispose() }
}

$opener = New-Object GameRes.Formats.KiriKiri.Xp3Opener
$scenePacks = @('data','upgrade','adult')
$order = @('data','video','fgimage','image','voice','evimage','steam','upgrade','upgrade2','upgrade3','adult','adult2')
foreach ($pack in (Get-ChildItem -LiteralPath $Game -Filter '*.xp3' -File)) {
    if ($pack.BaseName -notin $order) { throw "Unknown overlay order for $($pack.Name)" }
}
foreach ($name in $order) {
    $path = Join-Path $Game "$name.xp3"
    if (!(Test-Path -LiteralPath $path)) { continue }
    $view = [GameRes.ArcView]::new($path)
    try {
        $archive = $opener.TryOpen($view)
        if (!$archive) { throw "Could not read $name.xp3" }
        try {
            $files = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
            $manifest = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
            foreach ($entry in $archive.Dir) {
                if ($null -eq $entry.Extra -and $entry.Name -ne 'startup.tjs') {
                    throw "Unresolved archive entry in $name.xp3"
                }
                if ($entry.Name -notlike '*.scn') {
                    if ($name -in $scenePacks) {
                        foreach ($script in (Get-SceneManifest $archive $entry)) { $null = $manifest.Add($script) }
                    }
                    continue
                }
                $fileName = [IO.Path]::GetFileName($entry.Name)
                if (!$files.Add($fileName)) { throw "Duplicate scene in $name.xp3 ($fileName)" }
                $source = $archive.OpenEntry($entry)
                try {
                    $output = [IO.File]::Create((Join-Path "$Work/scenes" $fileName))
                    try { $source.CopyTo($output) } finally { $output.Dispose() }
                } finally { $source.Dispose() }
            }
            if ($name -in $scenePacks -and ($manifest.Count -eq 0 -or !$files.SetEquals($manifest))) {
                throw "Scene manifest mismatch in $name.xp3 (found $($files.Count), expected $($manifest.Count))"
            }
        } finally { $archive.Dispose() }
    } finally { $view.Dispose() }
}
