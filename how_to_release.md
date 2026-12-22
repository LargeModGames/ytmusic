# To create a release

Releases are automated via GitHub Actions using [`.github/workflows/cd.yml`](.github/workflows/cd.yml).

The workflow runs when you push a version tag.

1. Create the branch `release/vX.Y.Z` from the latest `main`.
2. Set the version in `Cargo.toml` and run `cargo check` to update `Cargo.lock`.
3. Run `tools/assemble_changelog.sh vX.Y.Z` (bash) to move the `changelog.d/` fragments into `CHANGELOG.md`.
4. Run the tests that call the live service: `cargo test --features browser-login -- --ignored --test-threads=1`.
5. Run `cargo publish --dry-run --locked`.
6. Open a pull request with the title `chore(release): vX.Y.Z`, and merge it when the CI is green.
7. Create an annotated tag on the merge commit and push only that tag:
   - `git tag -a vX.Y.Z -m "Release vX.Y.Z" origin/main`
   - `git push origin vX.Y.Z`
8. Wait for the run on the [Actions page](https://github.com/LargeModGames/ytmusic/actions). The `release` job creates a draft with the changelog of the version. `publish-cargo` uploads the crate to crates.io. `publish` then makes the release public. If a job fails, re-run that job alone.

A version on crates.io is permanent. It can be yanked, but not replaced.

## One-time setup

The upload uses the repository secret `CARGO_REGISTRY_TOKEN`. Create a token on [crates.io](https://crates.io/settings/tokens) with the scopes `publish-new` and `publish-update` for the crate `ytmusic`, and store it with `gh secret set CARGO_REGISTRY_TOKEN`.
