# Publishes a Veilr release to the public releases repo, which is what installed copies
# auto-update from (src-tauri/src/updater.rs).
#
#   .\scripts\publish-release.ps1 v0.1.0
#
# Takes the draft that release.yml created for <tag> (in the public repo when CI has the
# RELEASES_TOKEN secret, otherwise in this private repo), makes sure the public repo has it
# with all files, and publishes it. Needs `gh` signed in with access to both repos.
param(
    [Parameter(Mandatory = $true)][string]$Tag,
    [string]$Source = "yawdeals1/veilr",
    [string]$Public = "yawdeals1/veilr-releases"
)
$ErrorActionPreference = "Stop"

function Test-Release([string]$Repo) {
    # Windows PowerShell 5.1 turns a native command's stderr into an error record; with
    # "Stop" that would end the script on gh's expected "release not found".
    $ErrorActionPreference = "Continue"
    gh release view $Tag --repo $Repo --json tagName 2>$null | Out-Null
    return $LASTEXITCODE -eq 0
}

if (-not (Test-Release $Public)) {
    if (-not (Test-Release $Source)) { throw "No release $Tag in $Public or $Source. Has release.yml finished?" }
    $tmp = Join-Path ([IO.Path]::GetTempPath()) "veilr-release-$Tag"
    if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
    New-Item -ItemType Directory $tmp | Out-Null
    gh release download $Tag --repo $Source --dir $tmp
    if ($LASTEXITCODE -ne 0) { throw "Could not download the $Tag assets from $Source." }
    if (-not (Test-Path (Join-Path $tmp "latest.json"))) { throw "$Tag has no latest.json; installed copies couldn't update to it." }

    $exe = (Get-ChildItem $tmp -Filter *-setup.exe | Select-Object -First 1).Name
    $notes = "Download ``$exe`` and run it. Veilr installs to Program Files and updates itself when a new official release is published. Checksums are in ``SHA256SUMS.txt``."
    $flags = @("--draft", "--title", "Veilr $Tag", "--notes", $notes)
    if ($Tag.Contains("-")) { $flags += "--prerelease" }
    gh release create $Tag (Get-ChildItem $tmp).FullName --repo $Public @flags
    if ($LASTEXITCODE -ne 0) { throw "Could not create $Tag in $Public." }
    Remove-Item -Recurse -Force $tmp
}

gh release edit $Tag --repo $Public --draft=false
if ($LASTEXITCODE -ne 0) { throw "Could not publish $Tag in $Public." }
Write-Host "Published https://github.com/$Public/releases/tag/$Tag"
