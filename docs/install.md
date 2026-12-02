# Installing Veilr

Veilr runs on Windows 10 (version 2004 or later) and Windows 11, 64-bit.

## 1. Download

Get the installer from the [GitHub Releases page](https://github.com/yawdeals1/veilr/releases).
Each release has:

- `Veilr_<version>_x64-setup.exe`: the installer.
- `Veilr_<version>_x64-setup.exe.sha256` and `SHA256SUMS.txt`: checksums.

Download Veilr only from that page. Other sites may serve modified copies.

## 2. Check the download (recommended)

Veilr builds aren't code-signed yet (see [Why Windows warns you](#why-windows-warns-you)), so
the checksum is how you know the file is the one GitHub Actions built. In PowerShell, in the
folder you downloaded to:

```powershell
Get-FileHash .\Veilr_0.1.0_x64-setup.exe -Algorithm SHA256
```

Compare the `Hash` it prints with the line for that file in `SHA256SUMS.txt` on the release
page. Case doesn't matter. If they differ, delete the file and don't run it.

## 3. Run the installer

Double-click the installer. It installs for your user account only, so it doesn't ask for
administrator rights. If the WebView2 runtime is missing (rare: Windows 11 and up-to-date
Windows 10 already have it), the installer downloads it.

### Why Windows warns you

Windows SmartScreen shows a warning for programs that aren't signed with a code-signing
certificate, or that few people have downloaded yet. Veilr is free and has no company behind
it to pay for a certificate. We've applied for free signing from the SignPath Foundation;
until that's in place, you'll see one of these:

**"Windows protected your PC"** (blue window, SmartScreen):

1. Click **More info**.
2. Check that **App** shows the installer's file name and **Publisher** shows
   *Unknown publisher*.
3. Click **Run anyway**.

**Your browser says the file "isn't commonly downloaded"** (Edge or Chrome):

1. In the downloads list, open the **…** menu next to the file.
2. Choose **Keep** (Edge: then **Show more** → **Keep anyway**).

**Smart App Control** (Windows 11 clean installs only) can block unsigned apps outright and
has no "Run anyway" button. If it blocks Veilr, you can wait for a signed release, or build
Veilr from source. Turning Smart App Control off can't be undone without reinstalling
Windows, so we don't recommend doing that just for Veilr.

These warnings are about the missing signature, not about anything Veilr does. Veilr is MIT
licensed, every installer is built from the public source by
[GitHub Actions](../.github/workflows/release.yml), and the checksum in step 2 ties the file
to that build.

## 4. First run

Veilr starts with a setup wizard: pick an AI provider and paste your own API key (it's
stored in Windows Credential Manager, never in a file), then choose a transcription engine.
The overlay appears at the top right of your screen. Press **Ctrl+\\** to show or hide it.

To start Veilr when you sign in to Windows, turn on **Settings → Appearance → Start Veilr
when Windows starts**, or right-click the Veilr tray icon and tick **Launch at startup**.
It's off by default.

## Uninstalling

**Windows Settings → Apps → Installed apps → Veilr → Uninstall.** The uninstaller also
removes the launch-at-startup entry. Your data stays, so a reinstall picks up where you left
off. To remove it too, delete the folders `%APPDATA%\com.veilr.app` and
`%LOCALAPPDATA%\com.veilr.app` (sessions, settings, models, logs) and, in **Credential Manager → Windows Credentials**, the entries
for `veilr` (your API keys).
