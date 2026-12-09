# Releasing appd

appd has one release channel: GitHub Releases. Each release carries one Windows installer, built from a `v*` tag by the [Release workflow](.github/workflows/release.yml). There is no Homebrew cask, no macOS or Linux package, no npm package and no updater feed.

## Cut a release

1. Update the version in `apps/desktop/src-tauri/tauri.conf.json` and `apps/desktop/package.json`. They must match; the installer's name and the app's version come from `tauri.conf.json`.
2. On `main`, with CI green, commit the version and tag it:

   ```powershell
   git tag -a v0.7.0 -m "appd 0.7.0"
   git push origin v0.7.0
   ```

3. Pushing the tag runs the **Release** workflow. It checks that the tag matches `tauri.conf.json`, builds the installer with `pnpm tauri build --bundles nsis`, and publishes a GitHub Release with:
   - `appd_0.7.0_x64-setup.exe`
   - its `.sha256`
   - notes generated from the merged PRs, using the labels in [`.github/release.yml`](.github/release.yml)

4. Open the release, install the `.exe` on a clean Windows 11 machine (or a new user profile), and check that:
   - the tray icon appears and the window opens;
   - a Project on Windows starts, opens in the browser and stops;
   - Settings turns on **Launch appd at login**, and a sign-out/sign-in starts it in the tray;
   - Start All on login works when it is on.

## Building locally

The workflow runs the same command as [`apps/desktop/build-appd.ps1`](apps/desktop/build-appd.ps1):

```powershell
cd apps/desktop
.\build-appd.ps1
```

The installer is written to `src-tauri/target/release/bundle/nsis/`. To publish it by hand:

```powershell
Get-FileHash appd_0.7.0_x64-setup.exe -Algorithm SHA256
gh release create v0.7.0 appd_0.7.0_x64-setup.exe appd_0.7.0_x64-setup.exe.sha256 --generate-notes
```

## Versioning

[SemVer](https://semver.org), `0.x` for now. Tags are `vMAJOR.MINOR.PATCH`. The app's version is the one in `tauri.conf.json`; update it before tagging, so the tag, the installer and the app agree.

## Signing

The installer is not code-signed, so SmartScreen warns on first launch. Signing needs a Windows code signing certificate; it is not part of this fork's build. If one is added later, sign `appd.exe` and the NSIS installer with `signtool`, add the certificate to the workflow, and update the README's SmartScreen section.

## If a release is wrong

Delete the release and the tag, fix the problem, then tag again:

```powershell
gh release delete v0.7.0 --yes
git push origin :refs/tags/v0.7.0
git tag -d v0.7.0
```
