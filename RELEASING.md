# Releasing appd

appd has one release channel: GitHub Releases. Each release carries the Windows installer and the Linux `.deb`, `.rpm` and AppImage, each with the `appd` command bundled, built from a `v*` tag by the [Release workflow](.github/workflows/release.yml). There is no Homebrew cask, no macOS package, no npm package and no updater feed.

## Cut a release

1. Update the version in `apps/desktop/src-tauri/tauri.conf.json` and `apps/desktop/package.json`. They must match; the installer/package names and the app's version come from `tauri.conf.json`.
2. On `main`, commit the version and tag it:

   ```powershell
   git tag -a v0.7.0 -m "appd 0.7.0"
   git push origin v0.7.0
   ```

3. Pushing the tag runs the **Release** workflow. It checks that the tag matches `tauri.conf.json`, builds the `appd` command and stamps it with the same version, builds the Windows installer and the Linux packages, checks that every Linux package carries `/usr/bin/appd`, and publishes a GitHub Release with:
   - `appd_0.7.0_x64-setup.exe`
   - `appd-app_0.7.0_amd64.deb`, `appd-app-0.7.0-1.x86_64.rpm`, `appd-app_0.7.0_amd64.AppImage`
   - a `.sha256` for each file
   - notes generated from the merged PRs, using the labels in [`.github/release.yml`](.github/release.yml)

4. Open the release, install the artifacts on clean machines (or a new user profile), and check that:
   - on Windows, the tray icon appears and the window opens; a Project starts, opens in the browser and stops; Settings turns on **Launch appd at login**, and a sign-out/sign-in starts it in the tray; Start All on login works; `appd --version` beside the app reports `appd 0.7.0`;
   - on Linux, the `.deb`, `.rpm` and AppImage install and run; the tray icon appears and the window opens; a Project starts, opens in the browser and stops; `/usr/bin/appd --version` reports `appd 0.7.0` and `appd projects` lists Projects.

## Building locally

The workflow runs the same scripts as local builds:

```powershell
cd apps/desktop
.\build-appd.ps1
```

The installer is written to `src-tauri/target/release/bundle/nsis/`.

```sh
cd apps/desktop
./build-appd.sh
```

The `.deb`, `.rpm` and AppImage are written to `src-tauri/target/release/bundle/`, and the script checks that each carries the `appd` command. To publish artifacts by hand, checksum each file and pass them to `gh release create v0.7.0 ... --generate-notes`.

## Versioning

[SemVer](https://semver.org), `0.x` for now. Tags are `vMAJOR.MINOR.PATCH`. The app's version is the one in `tauri.conf.json`; update it before tagging, so the tag, the installer and the app agree.

## Signing

The Windows installer is not code-signed, so SmartScreen warns on first launch. Signing needs a Windows code signing certificate; it is not part of this fork's build. If one is added later, sign `appd-app.exe`, `appd.exe` and the NSIS installer with `signtool`, add the certificate to the workflow, and update the README's SmartScreen section. The Linux packages and AppImage are unsigned as well.

## If a release is wrong

Delete the release and the tag, fix the problem, then tag again:

```powershell
gh release delete v0.7.0 --yes
git push origin :refs/tags/v0.7.0
git tag -d v0.7.0
```
