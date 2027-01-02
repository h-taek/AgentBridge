# Installs the latest Ergane desktop app for the current Windows user.
# Run: irm https://ergane.work/install.ps1 | iex
$ErrorActionPreference = 'Stop'
# The progress bar makes downloads many times slower in Windows PowerShell.
$ProgressPreference = 'SilentlyContinue'
$latestUrl = 'https://github.com/h-taek/Ergane/releases/download/desktop-latest/latest.json'
if (-not [Environment]::Is64BitOperatingSystem -or [Environment]::OSVersion.Version.Build -lt 22000) {
  throw 'Ergane requires Windows 11 and a 64-bit system.'
}
# The installer ends a running Ergane, and its sessions with it.
if (Get-Process -Name 'ergane-desktop' -ErrorAction SilentlyContinue) {
  throw 'Close Ergane, then run this again.'
}
$temp = Join-Path ([IO.Path]::GetTempPath()) ('ergane-install-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $temp | Out-Null
try {
  $latest = Invoke-RestMethod -Uri $latestUrl -UseBasicParsing
  $url = $latest.platforms.'windows-x86_64'.url
  if (-not $url -or -not $url.StartsWith('https://github.com/h-taek/Ergane/releases/download/')) {
    throw 'The Windows download was not found.'
  }
  $installer = Join-Path $temp 'Ergane-setup.exe'
  Write-Host "Downloading Ergane $($latest.version)"
  Invoke-WebRequest -Uri $url -OutFile $installer -UseBasicParsing
  $process = Start-Process -FilePath $installer -ArgumentList '/S' -Wait -PassThru
  if ($process.ExitCode -ne 0) { throw "The installer exited with code $($process.ExitCode)." }
  Write-Host "Installed Ergane $($latest.version)."
} finally {
  Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue
}
