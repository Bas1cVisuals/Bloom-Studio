# Code Signing Policy

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/). *(Application pending.)*

## Project Roles

- **Project Owner / Author:** Ritesh Bera ([BAS1C VISUALS](https://bas1cvisuals.online/)) — `@Bas1cVisuals`
- **Committers & Reviewers:** `@Bas1cVisuals`
- **Release Approvers:** `@Bas1cVisuals` (manual approval required for every production signing request)

## Security & Privacy Commitments

1. **Open Source (MIT):** All source code is publicly available in this repository under the MIT License.
2. **No Malware, Adware, or Bundlers:** Bloom Studio does not bundle third-party offers, telemetry, ads, hidden miners, or tracking SDKs.
3. **CI-Built Artifacts Only:** Official Windows installers (`BloomStudio-Setup-*.exe`) and portable binaries (`Bloom-Studio-windows-*.exe`) are built strictly from tagged GitHub Actions workflow runs (`.github/workflows/release.yml`) with locked dependencies (`Cargo.lock`).
4. **Least-Privilege Workflows:** CI jobs run with `contents: read`; only the dedicated release publishing jobs hold `contents: write`.
5. **Integrity Verification:** Every GitHub release publishes `SHA256SUMS.txt`. The built-in update detector verifies HTTPS origin, release version, exact byte size, and SHA-256 digest before staging any download. Production builds will additionally enforce detached Ed25519 manifest verification once the offline release signing keypair is provisioned.
6. **Zero Bundled Third-Party Media:** Core releases contain no copyrighted `.pkg` scenes or Steam Workshop assets.

## Contact

Security or signing inquiries: open a private security advisory on GitHub or an issue at https://github.com/Bas1cVisuals/Bloom-Studio/issues.
