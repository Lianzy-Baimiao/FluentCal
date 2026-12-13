param(
    [string]$Source,
    [string]$Validator = (Join-Path $env:LOCALAPPDATA 'FluentCal\fluentcal.exe'),
    [string]$Destination = (Join-Path $env:LOCALAPPDATA 'FluentCal-Build\google-desktop.json')
)
$ErrorActionPreference = 'Stop'
if (-not (Test-Path -LiteralPath $Validator -PathType Leaf)) { throw 'FluentCal validation executable missing.' }
if (-not $Source) {
    $downloads = Get-ItemPropertyValue -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders' -Name '{374DE290-123F-4565-9164-39C4925E467B}'
    $downloads = [Environment]::ExpandEnvironmentVariables($downloads)
    $matchesForProject = @(Get-ChildItem -LiteralPath $downloads -File -Filter 'client_secret_*.apps.googleusercontent.com*.json' | Where-Object {
        if ($_.Name -notmatch '^client_secret_([0-9]+-[a-z0-9]+\.apps\.googleusercontent\.com)(?: \(\d+\))?\.json$') { return $false }
        $sha = [Security.Cryptography.SHA256]::Create()
        try {
            $hash = [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::ASCII.GetBytes($Matches[1]))).Replace('-', '')
            return $hash -eq 'e4e45376241e6127f99099937c0f438ebed5ed999573697ab7d7e7b0856eb3d8'
        } finally { $sha.Dispose() }
    })
    if ($matchesForProject.Count -ne 1) { throw 'Expected one matching FluentCal desktop download. Specify the downloaded file with -Source.' }
    $Source = $matchesForProject[0].FullName
}
if (-not (Test-Path -LiteralPath $Source -PathType Leaf)) { throw 'Desktop configuration download missing.' }
if (Test-Path -LiteralPath $Destination) { throw 'Existing build configuration preserved. Choose a separate destination to stage a replacement.' }
$parent = Split-Path -Parent $Destination
New-Item -ItemType Directory -Path $parent -Force | Out-Null
$staging = Join-Path $parent ('.google-desktop-' + [guid]::NewGuid().ToString('N') + '.tmp')
try {
    Copy-Item -LiteralPath $Source -Destination $staging
    $check = Start-Process -FilePath $Validator -ArgumentList ('--check-google-desktop "' + $staging + '"') -Wait -PassThru -WindowStyle Hidden
    if ($check.ExitCode -ne 0) { throw 'Google desktop configuration rejected. No configuration was installed.' }
    [IO.File]::Move($staging, $Destination)
    Write-Output 'FluentCal desktop configuration verified offline and saved for future builds.'
} finally {
    if (Test-Path -LiteralPath $staging) { Remove-Item -LiteralPath $staging }
}
