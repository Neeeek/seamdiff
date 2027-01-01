# Changelog

Notable changes to SeamDiff. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- A review opens with its file tree as it was left: that of every file or of
  the changes, shown or hidden, with the same folders open.
- Opened on a file without changes while others have them, a review says how
  many, and that `n` and `N` go to them.

### Changed

- A review opens, and reloads, on the file it was left at even if that one has
  no changes any more, for example once it is committed. A file moved by the
  changes is followed to its new path.
- `]` and `[` go through the files of the tree on screen: every file of the
  project in the tree of every file (`a`), the changed ones in the other or
  with the tree hidden. The toolbar counts the same files, and the header of
  the tree of every file says how many have changed.
- A reload keeps the folders closed in the tree of the changes.
- `n` and `N` with no changes that way from an unchanged file say that they
  are the other way.

### Fixed

- `a` with the tree hidden shows the tree of every file. After a file without
  changes was opened, by going back to it or from `o` or `/`, it showed an
  empty tree of the changes.

## [0.10.1] - 2026-12-27

### Added

- Long lines can be wrapped to the width of the editors: `z` turns it on and
  off, `--wrap` or `wrap=true` in `config.env` starts with it on.

## [0.10.0] - 2026-12-24

### Added

- The width of a tab can be set, from 1 to 16 columns: `--tab-width <n>`, or
  `tab_width` in `config.env`. The option wins over the setting.
- Where the keys go when a review opens can be set: `--focus tree` or
  `--focus diff`, or `focus` in `config.env`.
- A review opens where it was left: the same file, line and focus, in herdr,
  Claude Code or a terminal. Each branch and each comparison (`--branch`,
  `--staged`, revisions) has a place of its own.
- In a branch review, `v` marks the file on screen as viewed and goes to the
  next one that is not; `v` on a marked file takes the mark off. Marked files
  have a `✓` in the tree, and its header counts them. The marks are kept for
  the next time, and a file that has changed since loses its mark.
- With a folder selected in the tree, `v` marks every changed file in it, or
  takes the marks off when all have one.
- `n` and `N` pass by the viewed files until all are viewed; `]` and `[` go
  through every file.

### Changed

- A tab takes 2 columns by default, not 4.
- A review opens with the keys going to the file tree, not to the diff: `j`
  and `k` go through the files, `Enter` or `Tab` goes to the diff. `focus=diff`
  brings back what it was.
- With a folder selected in the tree, the screen says how many files have
  changed in it, not showing the last file any more, and `n`, `N`, `]` and `[`
  start from the folder. `Tab` goes back to that file.

## [0.9.1] - 2026-12-21

### Fixed

- A reload tries the merge with the fetched base again, so the conflict
  labels go once the conflict is resolved (and come when a commit makes
  one). In Claude Code, calling a review opened with a fetch again fetches
  again, as in herdr.
- A file that would conflict has its header label also when opened
  unchanged, from the tree of every file.
- A fetch left running when the review ends stops by itself after a minute.
- Clearer messages: a branch with no commit in common with the base says
  so; origin's HEAD naming a branch that is gone falls back to
  `origin/main` and the rest; a repository git refuses gives git's reason.
- `--files`: long paths in the headers keep the files' names.
- A changed file whose lines are the same says what changed: the mode
  (`644 → 755`), a file turned into a symbolic link or back, the line
  endings (`LF → CRLF`) or the newline at the end, not "No differences".
- A version git cannot give (a partial clone with its remote out of
  reach, a damaged object) is said with git's reason, not shown as an
  empty file; in `--staged` during a merge, an unmerged file says so.
- Conflicts in a file the base renamed, and a folder in the way of a file,
  are marked on the files you have, not only counted.
- Small things: the agent's name is quoted in the command the repository
  list shows, lines found in CRLF files no longer end in `·`, the installer's
  `wget` stays on https, and Claude Code's socket goes in the user's runtime
  folder where there is one.

## [0.9.0] - 2026-12-21

### Added

- After a fetch of the base (`--branch --fetch`, `F`, `Shift+F5`), a trial
  merge tells which files would conflict with it: a red label in the
  toolbar, the files red with `!` in the tree, a label in the file's header
  and why in the status bar. It needs git 2.38 or later and touches no
  branch, index or file.
- Plain reviews check too: `--fetch`, `fetch=true` and `F` work without
  `--branch`, and the message after the fetch names the files that would
  conflict. The README suggests `F10` for the branch review.

### Fixed

- A reload works out HEAD, the base and named revisions again: after a
  commit, the committed work no longer shows as uncommitted.
- Files of many repeated lines (one value per line, a JSON array) no
  longer freeze the viewer for seconds or minutes: the line comparison
  comes from `gix-imara-diff`, where the slow step is fixed.
- `config.env`: a `#` comment after a value, as in the README's example,
  is no longer part of the value.
- Opening a review no longer writes `.git/index` (`git diff` refreshes a
  copy) and never runs the repository's hooks.
- `--staged`: a file named like `0:x.txt` shows its own staged text, not
  that of `x.txt`.
- A file name that is not UTF-8 is listed, read and compared as itself,
  its odd bytes shown as `\xE9`.
- Variation selectors after ASCII, several in a row, and a few other
  characters with no width are tagged like other hidden characters.
- A path deleted in the index and back as an untracked file is one
  changed file, not two; a reload could miscount it.
- The tree appears when a reload finds more than one file; `r` with
  `--files` reads the two files again; git never asks for a password over
  the review.

## [0.8.1] - 2026-12-20

### Fixed

- After a reload (`r`, `F5`) the status bar read as if files had just been
  updated ("1 file changed") each time. It now says how the files with
  changes compare with before: "the same 1 file with changes", or how many
  are new and how many no longer have changes.

## [0.8.0] - 2026-12-20

### Added

- `a` switches the file tree to every file of the project, so the code around
  the changes can be read: any file opens from it, an unchanged one alone,
  with its highlighting. Folders with changes in them start open and are
  colored.
- `o` or `Ctrl+P` finds a file of the project by the letters of its name, the
  best matches first, also typed in a Russian layout (`ыкс.сфкеюеы` finds
  `src/cart.ts`).
- `/` searches the text of every file of the project (`git grep`, in the
  background) and opens the file of a line found at that line. In a Russian
  layout `.` opens it too: it is the key `/` is on. A search goes on when its
  window closes, and its lines are there when it opens again. It never
  fetches the files a partial clone lacks.
- `F5` reloads, like `r`, and `Shift+F5` fetches and reloads, like `F`, even
  while the finder is open. herdr and Claude Code send them when a review is
  called again, so the call no longer types a letter into the finder.
- The list of keys has every key, the file tree's and the finder's too, and
  scrolls with `j` and `k` where the screen is too short for it; on a wide
  screen it is in two columns.
- The status bar names `a`, `o` and `/`, and so does a review with no
  changes.
- Counts say "1 file", not "1 files".

### Fixed

- An untracked repository inside the project was a row without a name in
  the file tree; it shows under its own name now.

## [0.7.0] - 2026-12-20

### Added

- `--snapshot <file>.cells` writes the frame as text followed by a map of
  the background colors. Snapshot tests of the whole screen use it.
- `--keys` takes pointer events too: `click:X,Y`, `press:X,Y`, `drag:X,Y`,
  `release:X,Y` and `wheel-down:X,Y` (`-up`, `-left`, `-right`, with
  `shift-` before them). A snapshot draws the screen before each of them, as
  the terminal does, so clicks land where the frame put things.

### Changed

- `--files` names the two files with `~` for the home folder, like the rest
  of SeamDiff.

### Fixed

- In Claude Code, the review could fail to start when an earlier one with
  the same process id had been killed outright: the folder of its socket
  was still there. It is now removed first.
- With `fetch` on in config.env, a `--branch` review opened in herdr with a
  `--` among its arguments took `--fetch` for a revision. It now goes
  first, as it already did in Claude Code.
- Arguments that do not go together are refused before anything opens:
  more than two revisions, two of `--staged`, `--branch` and `--files`, or
  revisions with one of them. `--staged --branch` used to review the staged
  changes and drop `--branch` without a word.

## [0.6.0] - 2026-12-17

### Added

- SeamDiff inside Claude Code, without herdr: `/plugin install seamdiff
  --marketplace Neeeek/seamdiff`, then `/seamdiff`. The review takes
  the whole window; closed and called again, it opens where you left it. The
  README lists what differs from the review in herdr.
- `f` moves between the tree and the diff as `Tab` does, and `d` and `u`
  scroll half a page without Ctrl.

### Changed

- The repository is now `Neeeek/seamdiff` (it was `Neeeek/herdr-seamdiff`).
  GitHub redirects the old address.

## [0.5.0] - 2026-12-17

### Added

- Keys work with a Cyrillic keyboard layout on (Russian, Ukrainian,
  Belarusian): a letter counts as the one on the same key of a US keyboard,
  so `т` is `n` and `х` `ъ` are `[` `]`. This goes for the repository list
  too. `,` opens the help as `?` does, being on the same key in the Russian
  PC layout.
- `b` or `Backspace` goes back from a review to the repository list it was
  opened from, with that repository still chosen, so that reviewing the next
  one takes no closing and reopening.

### Changed

- A new or deleted file, shown alone, is no longer plain on the editor's
  background: its lines have a light green tint when it is new and a light
  red one when it is deleted. Its header starts with a `NEW FILE` or
  `DELETED FILE` label in the tree's color (red for deleted), which reads
  `NEW FILE (untracked)` for a file git does not know yet, then the path,
  and ends with the only version the file is in (`only in Working tree`),
  which is why it is shown alone.

## [0.4.1] - 2026-12-15

### Changed

- A new or deleted file is shown alone across the whole width, as plain code,
  instead of beside an empty editor with every line in the color of a change.
  Its header says what it is: new, deleted, or new and not added to git yet
  (untracked, the orange ones in the tree).

## [0.4.0] - 2026-12-15

### Added

- A review called from a folder outside any git repository opens on a list of
  the repositories around to choose from (herdr opened a level above them,
  say), instead of failing: those the workspace's panes and agents work in,
  then those of `repos=` in `config.env` in that folder, or else those found
  up to `scan_depth` folders below it (2 by default). The search is
  remembered for each folder; `r` searches again. The pane becomes the review
  of the repository chosen, or takes you to its review when one is open.

### Changed

- Without a repository to choose from, `open-pane` says how to name one
  (`-C`, `--agent`, `repos=`) instead of listing commands.

## [0.3.0] - 2026-12-15

### Added

- `open-pane -C <dir>` and `open-pane --agent <name>`: review the repository
  at a path, or the one a herdr agent works in, from wherever the review is
  called; the tab label and the reuse of an open review follow that
  repository.
- `open-pane` runs from scripts, terminals in herdr panes and key bindings,
  with any arguments, outside the plugin's actions (`open-pane -h`).
- `--fetch` (and `fetch=true` in `config.env`): a branch review fetches the
  default branch from origin first, in the background; offline it stays on
  the local base and says so in the toolbar. `F` fetches again.
- The base of a branch review shows in the toolbar and the editor header as
  `base 3f2c1a9 (origin/main)`, with the ref's tip when it has moved on:
  `base 3f2c1a9 (origin/main @ a01e18e)`.

### Changed

- `--branch` prefers `origin/main` and `origin/master` to a local `main` or
  `master`, which is often behind (origin's HEAD still comes first).
- A review called from a pane outside any git repository opens nothing and
  lists the repositories of the workspace's panes, with the command that
  opens each.
- Arguments reach the review pane whole: a path with a space stays one.

### Fixed

- On a narrow toolbar, what is compared no longer overwrites the difference
  count; the help hint, then the right-hand side, give way first.

## [0.2.0] - 2026-12-15

### Added

- `placement=dock`: in a tab split in two, such as a lead agent beside a grid
  of other agents, the review covers the second half and leaves the first on
  screen. The covered panes keep running in a tab of their own and come back
  in the same arrangement when the review closes, however it closes. A tab
  that is not split gets a review tab as before.
- `seamdiff.restore` action: puts back panes that a docked review moved aside,
  for a review that was killed before it could.

### Changed

- Releases publish the crate to crates.io too, through Trusted Publishing.

## [0.1.1] - 2026-12-15

### Added

- Release builds for Linux (static, musl) and macOS, x86_64 and arm64, with
  SHA-256 checksums and build provenance attestations.

### Changed

- `herdr plugin install` and `herdr plugin update` download the release
  build for the system and verify its checksum, so installing needs neither
  Rust nor a C compiler. Elsewhere they still build from source.
- Published on crates.io: `cargo install seamdiff`.
- The README no longer compares SeamDiff with other products.

## [0.1.0] - 2026-12-15

First public release.

### Added

- Side-by-side diff of git changes: a tree of changed files and two editors
  joined by curved bands, with no filler lines on either side.
- Synchronized scrolling led by the editor you scroll, word-level highlighting
  inside modified blocks, syntax highlighting, and an ignore-whitespace mode.
- Comparisons of HEAD with the working tree (untracked files included), HEAD
  with the index, the branch with its merge base, any two revisions, or two
  files outside git.
- herdr plugin: actions for the working tree, the index and the branch. The
  review opens in a tab of its own (`Diff | <project>`) after the current one
  and is selected; calling it again reloads the open review; `q` returns to
  the tab it was called from. Placement and tab position are configurable.
- Protections for reviewing untrusted repositories: no terminal escape
  sequences from file contents or names, visible markers for invisible Unicode
  characters, size limits, no `core.fsmonitor`, and a check that a reused pane
  still runs the viewer.

[Unreleased]: https://github.com/Neeeek/seamdiff/compare/v0.10.1...HEAD
[0.10.1]: https://github.com/Neeeek/seamdiff/compare/v0.10.0...v0.10.1
[0.10.0]: https://github.com/Neeeek/seamdiff/compare/v0.9.1...v0.10.0
[0.9.1]: https://github.com/Neeeek/seamdiff/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/Neeeek/seamdiff/compare/v0.8.1...v0.9.0
[0.8.1]: https://github.com/Neeeek/seamdiff/compare/v0.8.0...v0.8.1
[0.8.0]: https://github.com/Neeeek/seamdiff/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/Neeeek/seamdiff/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/Neeeek/seamdiff/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/Neeeek/seamdiff/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/Neeeek/seamdiff/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/Neeeek/seamdiff/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/Neeeek/seamdiff/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/Neeeek/seamdiff/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/Neeeek/seamdiff/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/Neeeek/seamdiff/releases/tag/v0.1.0
