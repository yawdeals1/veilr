# Decision: code signing and SmartScreen (A5-07)

| | |
|---|---|
| Task | A5-07 |
| Requirements | BLD-005, PRD-5 |
| Date | 2 December 2026 |
| Status | **Deferred** (2 December 2026): v1 ships unsigned. The application below is kept for when signing is picked up again. |

## Decision

- v1 ships **unsigned** (BLD-005 allows this). Installing past SmartScreen is explained in
  [../install.md](../install.md), which the README should link from its Install section.
- We apply to the **SignPath Foundation** for a free OSS certificate. It is the only free
  option that gives a real Authenticode certificate Windows trusts. Self-signed certificates
  don't help with SmartScreen, and Azure Trusted Signing costs money and needs a verified
  legal entity.
- With SignPath, the certificate's publisher is **"SignPath Foundation"**, not Veilr. SmartScreen
  reputation builds up on that certificate across releases.

## SignPath Foundation conditions, and where Veilr stands

Read from signpath.org on 2 December 2026. Their code of conduct is marked as a draft, so
check it again before applying.

| Condition | Veilr |
|---|---|
| OSI license, no commercial dual-licensing | MIT, single license. `cargo deny` and `pnpm licenses:check` block GPL and similar. |
| No proprietary code | None. Every dependency is OSS (CON-05). |
| No malware or PUPs; respects privacy; data to other systems only with a privacy policy and an opt-out | No telemetry and no backend. Network calls go only to providers the user configures, with the user's own keys. |
| Actively maintained | Yes. |
| Already released in the form to be signed | **Not yet.** `v0.1.0-test` is a draft release. Publish a release first (for example `v0.1.0`), then apply. |
| Functionality documented on the download page | README and release notes. |
| Install and uninstall announced and provided | NSIS installer with an uninstaller (A5-01). |
| No hacking or security-scanning tools | Not applicable. Screen-share hiding is a privacy feature and is described as best-effort. |
| Signing team maintains the repo and build scripts; MFA on SignPath and GitHub for all members | Maintainers must turn on GitHub 2FA. |
| Roles: authors, reviewers, approvers | See the policy section below. |
| Builds are automated from the repository source; each signing request is approved by hand | `release.yml` builds on GitHub Actions. Signing gets added there as a SignPath step after approval. |
| File metadata: product name and version the same on every signed file | Tauri sets `ProductName = Veilr` and the version from `tauri.conf.json` on both the app exe and the installer. |

## Code signing policy section (for the README, once accepted)

SignPath requires this on the project home page, under a heading or link named exactly
"Code signing policy". Paste it into `README.md` (not a Track A file, so a maintainer adds
it) when the application is accepted:

```markdown
## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

- Committers and reviewers: [Veilr maintainers](https://github.com/yawdeals1/veilr/graphs/contributors)
- Approvers: [repository owner](https://github.com/yawdeals1)

Privacy policy: This program will not transfer any information to other networked systems
unless specifically requested by the user or the person installing or operating it. Veilr
sends audio, transcripts and screenshots only to the AI and transcription providers you
configure, using your own API keys.
```

## Application draft

Submit at <https://signpath.org/apply>. The form is rendered by script and couldn't be read
here, so these answers cover what such forms usually ask. Adjust them to the form's fields.

- **Project name:** Veilr
- **Repository:** https://github.com/yawdeals1/veilr
- **License:** MIT
- **Description:** A free Windows desktop AI copilot. A transparent overlay transcribes your
  microphone and system audio, reads the screen when asked, and streams suggestions from the
  AI provider you choose. No accounts, no backend, no telemetry: users bring their own API keys.
- **Download page:** https://github.com/yawdeals1/veilr/releases
- **What gets signed:** `veilr.exe` and the NSIS installer `Veilr_<version>_x64-setup.exe`.
- **Build system:** GitHub Actions (`.github/workflows/release.yml`), triggered by `v*` tags.
- **Team:** the repository owner (author, reviewer, approver). List other maintainers here.

## What happens after acceptance

1. Install the SignPath GitHub app on the repository and create the project, artifact
   configuration (exe inside the NSIS installer, plus the installer) and a release-signing policy
   with manual approval.
2. In `release.yml`: upload the unsigned installer as an artifact, call
   `signpath/github-action-submit-signing-request`, and publish the signed file and its
   checksums. Checksums must be computed **after** signing.
3. Add the "Code signing policy" section above to the README and the release notes.
4. Update [../install.md](../install.md): drop the "Unknown publisher" steps and say the
   publisher shown is "SignPath Foundation".
