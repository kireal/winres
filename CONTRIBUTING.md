# Contributing to WinRes

Bug reports, hardware compatibility notes and pull requests are welcome.

## Report a problem

Open an [issue](https://github.com/kireal/winres/issues) with the WinRes version, Windows version, what you did, what you expected and what you saw. For a counter discrepancy, include the relevant hardware, sampling interval and sensor source shown in WinRes. For a layout issue, include window dimensions and Windows display scaling.

Check images and logs for private information before posting. For a screenshot with process and adapter names masked, use `.\WinRes.exe --snapshot .\preview.png --private --after 20`. Hardware characteristics and drive letters may remain visible.

## Run and test

Install stable Rust for Windows x64 with the MSVC toolchain, rustfmt, Clippy, the Visual Studio C++ Build Tools and the Windows SDK. Use Git for Windows in the standard Program Files location for the offline collector tests. PowerShell 7 is recommended.

```powershell
cargo run --release --locked
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
.\scripts\Test-Viewer.ps1
```

The full local check is `.\build.ps1 -Check`. It builds the standalone executable and verifies both ZIP archives, the Mac sampler digest and the final EXE in an isolated CLI profile. If the previous build is running, use `.\build.ps1 -Check -OutputDirectory .\dist\preview`. When working in a Git checkout, stage new Rust modules, SQL, scripts and viewer assets before packaging so they appear in the source ZIP.

The separate Edge check runs a synthetic dashboard at five viewport sizes. Pass `-GenerateOnly` to generate a local test page for manual inspection. See [the technical notes](docs/Sources.md) for opt-in benchmarks and sampler provenance.

## Send a change

1. Fork the repository and make a branch for one change.
2. Keep device queries off the UI thread. Treat missing sensor values as unavailable. Include a test for counter math or behavior changes.
3. For UI work, check compact and large layouts and add a privacy-reviewed screenshot if practical. Keep Byte local and base its statements on observed readings.
4. If you update a dependency or the package version, update `Cargo.lock` as needed. After building, regenerate the bundled license notices with `.\scripts\Notices.ps1 -Path THIRD-PARTY.txt` and review the diff.
5. Open a pull request against `main` with a short explanation and the checks you ran. Windows CI uploads a test executable for the proposed changes.

## Releases

Maintainers publish by pushing a stable tag matching the version in `Cargo.toml`, such as `v0.1.0`, from a reviewed main commit. The tagged workflow runs the Windows checks, verifies SHA-256 hashes and posts the EXE, portable and source ZIPs, and checksums to GitHub Releases. Pull requests only run the read-only build job.
