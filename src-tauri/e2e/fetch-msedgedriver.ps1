# Downloads the msedgedriver that matches the installed WebView2 Runtime (A5-04).
# tauri-driver drives WebView2 through it, and the two versions must match exactly.
#
#   powershell -File src-tauri/e2e/fetch-msedgedriver.ps1 [-OutDir target/e2e]
#
# Prints the path of msedgedriver.exe on the last line.
param([string]$OutDir = "target/e2e")

$ErrorActionPreference = "Stop"

$keys = @(
  "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
  "HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
  "HKCU:\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
)
$version = $null
foreach ($k in $keys) {
  $pv = (Get-ItemProperty $k -ErrorAction SilentlyContinue).pv
  if ($pv -and $pv -ne "0.0.0.0") { $version = $pv; break }
}
if (-not $version) {
  throw "WebView2 Runtime not found. Install it from https://developer.microsoft.com/microsoft-edge/webview2/ and try again."
}

$dir = Join-Path $OutDir "msedgedriver-$version"
$exe = Join-Path $dir "msedgedriver.exe"
if (-not (Test-Path $exe)) {
  New-Item -ItemType Directory -Force $dir | Out-Null
  $zip = Join-Path $dir "edgedriver_win64.zip"
  $url = "https://msedgedriver.microsoft.com/$version/edgedriver_win64.zip"
  Write-Host "Downloading msedgedriver $version from $url"
  Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
  # Not Expand-Archive: launched from PowerShell 7 (as GitHub's `run` steps are),
  # Windows PowerShell inherits a PSModulePath that loads an incompatible Archive module.
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  [System.IO.Compression.ZipFile]::ExtractToDirectory((Resolve-Path $zip).Path, (Resolve-Path $dir).Path)
  Remove-Item $zip
}
(Resolve-Path $exe).Path
