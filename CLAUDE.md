# Notes for working on filament-manager

## Git and privacy (read before committing or pushing)

- **Only the GitHub noreply address may appear on GitHub:** `4441007+OddmarDam@users.noreply.github.com`,
  as author, committer and tagger. Never a personal email address. A clone made for GitHub work should
  have `git config user.email 4441007+OddmarDam@users.noreply.github.com`; check `git config user.email`
  before the first commit on a new machine.
- Turn on the guard once per clone: `git config core.hooksPath .githooks`. The pre-push hook refuses a
  push to GitHub that contains another email, or the local `main` branch.
- Two remotes: `github` (public) and `origin` (the private NAS). The NAS `main` keeps the full private
  history; GitHub's `main` is the local `public` branch. Never push local `main` to GitHub: cherry-pick
  onto `public` and `git push github public:main`.
- **Always cherry-pick:** every commit made on `main` is cherry-picked onto `public` right after
  (same noreply author), so the two branches never drift apart. Pushing to GitHub and the NAS still
  waits for Oddmar's OK (the standing OK is only to push `main`, `public` and tags to the NAS whenever
  GitHub is pushed). Use the noreply address for every commit on every branch.
- When cherry-picking onto `public`, the committer comes from the environment, so set
  `GIT_COMMITTER_EMAIL` and `--author` to the noreply address too (`git log -1 --format='%ae %ce'`).
- On 2026-11-30 the commits after v0.1.1 (v0.1.2 and the `custom-brands` branch) were rewritten because
  they carried a personal address; GitHub, the NAS `public` branch and the v0.1.2 tag were force-pushed.

## Releasing

1. Bump the version in `Cargo.toml` (and `Cargo.lock` via `cargo build`), commit on `public` (noreply
   address) and `main`, push `public:main` to GitHub and wait for CI to pass.
2. Tag on `public` with the noreply tagger (`GIT_COMMITTER_EMAIL=… git -c user.email=… tag -a vX.Y.Z`)
   and push the tag to GitHub. CI builds the downloads and makes a **draft** release.
3. **Sign it:** `tools/sign-release.sh vX.Y.Z`. It checks the downloads, signs each one with the
   release key and uploads the `.sig` files. The updater refuses a release without valid signatures.
4. Add the release notes and publish (`gh release edit vX.Y.Z --notes-file … --draft=false --latest`).

winget: `tools/winget-manifest.sh vX.Y.Z` writes the manifests for a published release. Keep its
`PrivacyUrl` line (README `#privacy`): the winget moderators require it (policy 1.5.1), so the README
must keep its Privacy section.

The release signing key is `~/.config/filament-manager-release/release_key` on Oddmar's Linux PC
(made 2026-11-30; its public half is `assets/release-signing.pub`, built into the app). **Never put
the private key on GitHub, not even as an Actions secret**: anyone who could change the workflow
could then sign a release. Release from a machine that has the key. If the key is lost, updates
stop working: users have to download one release by hand that carries a new public key.

## Look and screenshots

- All colours, fonts and shared widgets (cards, pills, primary buttons, banners) are in `src/theme.rs`.
  Don't write `Color32::from_rgb` in a window: use `theme::red(ui)` etc., so it works in dark and light.
  A test checks the contrast of both palettes. The font is Inter (OFL, `assets/fonts/`).
- After a UI change, refresh the pictures: `FM_SCREENSHOTS=docs/screenshots ./target/release/filament-manager`
  (sandboxed demo). `FM_SCREENSHOTS_THEME=light` takes the light theme; use another folder for those.
