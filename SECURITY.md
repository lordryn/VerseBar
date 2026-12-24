# Security Policy

## Reporting a Vulnerability

If you discover a security vulnerability in VerseBar, please **do not** open a public issue.

Instead, report it privately via GitHub Security Advisories on this repository with:

- A clear description of the issue and its potential impact.
- Steps to reproduce or a minimal proof of concept.
- Your Windows version and VerseBar version.

We will acknowledge receipt within 5 business days and work with you on a coordinated fix before public disclosure.

## Supported Versions

| Version | Supported |
| ------- | --------- |
| 1.0.x   | Yes       |

## Security Design Principles

- **Single-machine operation:** VerseBar runs locally on your PC and does not open inbound network listeners by default.
- **Zero telemetry:** VerseBar collects no usage analytics, crash dumps, or personal data.
- **Local secrets & state:** User settings, watchlists, and local cache files are stored strictly under the user profile on disk.
- **Allowlisted SC 5.0 actions:** Only explicitly permitted local telemetry actions can be dispatched over the loopback gRPC connection.
- **Signed releases (roadmap):** Official Windows installers and binaries are planned to be Authenticode-signed via SignPath Foundation and verified against signed release manifests.
