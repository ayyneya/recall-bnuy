# Security

This is Bunni, a fork of [Recall](https://github.com/AsherJN/recall). For a problem in Recall itself, follow
Recall's own instructions.

## Reporting a problem in Bunni

Please do not open a public issue for a security problem. Use **Report a vulnerability** on this repository's
**Security** tab instead; only neya sees it. Say which version you have (About in the app) and what you found.

Most useful are problems with updates: anything that makes an installed Bunni accept an update not built by this
repository's release workflow, or makes it replace itself with something it did not check.

## What Bunni trusts

- Updates come only from this repository's releases, and an installed copy accepts only an app signed with one
  certificate, pinned in the app. A patch is checked file by file against that signature before it is used.
- Releases are built, signed and published by GitHub Actions from the `bnuy` branch. The jobs that hold the
  certificate run no code from the repository. How a release is made is in [docs/RELEASING.md](docs/RELEASING.md).
- Bunni is not notarized by Apple. See [docs/BUNNI.md](docs/BUNNI.md) for what that means when you install it.
