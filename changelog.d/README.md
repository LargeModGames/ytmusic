# Changelog fragments

Each change that users of the crate notice adds one file here instead of a line
in `CHANGELOG.md`, so two open PRs never conflict over the changelog.

- Path: `changelog.d/<section>/<issue>-<short-name>.md`, for example
  `changelog.d/fixed/4-guest-visitor-id.md`. Without an issue, use the short
  name alone.
- Sections: `added`, `changed`, `removed`, `fixed`, `security`, `performance`,
  `documentation`, `internal`.
- Content: the entry exactly as it will appear in `CHANGELOG.md`, one bullet:

  ```markdown
  - **The visitor id of a guest is reported**: `YtMusic::session_changes` now also wakes when a guest gets its first visitor id ([#4](https://github.com/LargeModGames/ytmusic/issues/4)).
  ```

At release, `tools/assemble_changelog.sh vX.Y.Z` moves every fragment into a new
section of `CHANGELOG.md` and deletes the files.
