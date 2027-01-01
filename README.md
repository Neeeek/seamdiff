# SeamDiff

[![CI](https://github.com/Neeeek/seamdiff/actions/workflows/ci.yml/badge.svg)](https://github.com/Neeeek/seamdiff/actions/workflows/ci.yml)
[![Security audit](https://github.com/Neeeek/seamdiff/actions/workflows/audit.yml/badge.svg)](https://github.com/Neeeek/seamdiff/actions/workflows/audit.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A side-by-side diff viewer for the terminal, made for reviewing what your
agents changed: a tree of changed files and two editors, joined by curved bands
that show which lines became which. Neither side gets filler lines: each editor
shows its file as it is, and the two scroll together. It runs in
[herdr](#in-herdr), inside [Claude Code](#in-claude-code) and in
[any terminal](#in-any-terminal).

![SeamDiff: a file tree on the left, the old and the new version of a file side by side, with curved bands between changed blocks](docs/screenshot.svg)

## Contents

- [Features](#features)
- [Install](#install)
  - [Building from source](#building-from-source)
- [In herdr](#in-herdr)
  - [Choosing a repository](#choosing-a-repository)
  - [Branch reviews](#branch-reviews)
  - [Another repository, from scripts and keys](#another-repository-from-scripts-and-keys)
  - [Beside a lead agent](#beside-a-lead-agent)
- [In Claude Code](#in-claude-code)
- [In any terminal](#in-any-terminal)
- [Keys](#keys)
- [Safety](#safety)
- [Development](#development)
- [License](#license)

## Features

- Line blocks come from a histogram diff (imara-diff, the algorithm git uses).
  Changed words inside a modified block get a brighter background.
- Syntax highlighting comes from syntect with bat's syntaxes, in a dark scheme.
- Scrolling stays in step: the other editor keeps the matching line a third of
  the way down the screen. Where one side has lines the other lacks, that side
  scrolls through them a line at a time while the other waits, so no line is
  skipped.
- A new or deleted file has nothing to compare with: it takes the whole width,
  as plain code on a light green (new) or red (deleted) background. Its header
  puts a `NEW FILE` or `DELETED FILE` label before its path, or an orange
  `NEW FILE (untracked)` when git does not know the file yet, and names the
  only version it is in.
- The tree colors files by their state: blue modified, green new, orange new
  but untracked, gray and struck through deleted.
- Bands are drawn with eighth-block characters, so their curves move in 1/8 of a
  row.
- In herdr and Claude Code, a folder that holds several repositories opens on a
  [list of them](#choosing-a-repository), and a review goes back to it.
- [Keys](#keys) work with a Cyrillic keyboard layout on too.
- Built to open repositories you do not trust (see [Safety](#safety)).

## Install

| Where | Install | Open |
| --- | --- | --- |
| [herdr](#in-herdr) | `herdr plugin install Neeeek/seamdiff` | a key you bind |
| [Claude Code](#in-claude-code) | `/plugin install seamdiff --marketplace Neeeek/seamdiff` | `/seamdiff` |
| [any terminal](#in-any-terminal) | `cargo install seamdiff`, or a [release](https://github.com/Neeeek/seamdiff/releases) | `seamdiff` |

It runs on Linux and macOS, x86_64 or arm64. herdr and Claude Code download the
release build for your system and check it against the release's SHA-256
checksums; they need no Rust.

### Building from source

Where there is no release build (another platform, or no network), herdr and
Claude Code build from source instead. That needs Rust 1.88 or newer
([rustup](https://rustup.rs)) and a C compiler for the bundled Oniguruma regex
library: `build-essential` on Debian and Ubuntu, the Xcode Command Line Tools
on macOS. To run a local checkout:

```sh
cargo build --release
herdr plugin link "$PWD"
```

For Claude Code, see [CONTRIBUTING.md](CONTRIBUTING.md#in-claude-code).

## In herdr

Install it from the [herdr plugin marketplace](https://herdr.dev/plugins/) or
with the command above; it needs herdr 0.9 or newer. `herdr plugin update
seamdiff` brings a new version.

Bind the action to a key in `~/.config/herdr/config.toml`:

```toml
[[keys.command]]
key = "f9"
type = "plugin_action"
command = "seamdiff.open"
description = "review changes"

[[keys.command]]
key = "f10"
type = "plugin_action"
command = "seamdiff.open-branch"
description = "review the branch"
```

If herdr is running, `herdr server reload-config` makes it read the key.
Many terminals keep Shift with a function key to themselves, so plain
function keys are the safe choice.

Actions:

| Action                 | Compares                                       |
| ---------------------- | ---------------------------------------------- |
| `seamdiff.open`        | HEAD ↔ working tree, untracked files too       |
| `seamdiff.open-staged` | HEAD ↔ index                                   |
| `seamdiff.open-branch` | merge base with origin/main ↔ working tree     |

The viewer reviews the repository of the focused pane (another one:
[below](#another-repository-from-scripts-and-keys)) in a tab of its own,
`Diff | <project>`, next to the tab you called it from, which stays as it was.
Calling the action again for the same repository goes back to that review and
reloads it; `q` closes the tab. Outside any git repository the pane opens on a
[list](#choosing-a-repository) of the repositories around.

Pane placement and default arguments can be set in `config.env` in the folder
that `herdr plugin config-dir seamdiff` prints:

```sh
tab_position=next  # where the tab goes: next (default, after the current tab), first or last
placement=dock     # tab (default), dock, overlay, zoomed or split
args=-w            # e.g. always ignore whitespace
tab_width=4        # columns a tab takes, 1 to 16 (default 2)
focus=diff         # where the keys go at first: tree (default) or diff
wrap=true          # wrap long lines to the width of the editors
fetch=true         # fetch origin's default branch first, check for conflicts (below)
scan_depth=2       # how deep the repository list looks below a folder (0: not at all)
repos=~/work/shop/api:~/work/shop/web  # or name the repositories yourself
```

As in a shell, `#` after a blank starts a comment, and quotes keep a value
with blanks or `#` as it is.

### Choosing a repository

In a folder that is not in a git repository but holds several, the review opens
on a list of them:

![The list of repositories in ~/work/shop: api, libs/ui and web, each with its branch](docs/repositories.svg)

| Keys                        | Action                                       |
| --------------------------- | -------------------------------------------- |
| `Enter`, a digit or a click | review that repository, in the same pane     |
| `b` `Backspace`             | in the review: back to the list              |
| `r` `F5`                    | look for repositories again                  |
| `q` `Esc`                   | close the list, or the review opened from it |

In herdr, the list starts with the repositories the workspace's panes and agents
work in, and says who works where. If a review of the one you choose is open
already, you go to that review. The status bar shows the command that opens the
chosen repository from a [script](#another-repository-from-scripts-and-keys).

The rest comes from the folder itself: the repositories up to two folders below
it. Hidden folders, `node_modules`, `target`, `vendor`, `dist` and `build` are
skipped, and repositories are not searched inside. The search is remembered, so
the list opens at once the next time.

Two settings in [`config.env`](#in-herdr) change that:

- `scan_depth` is how many folders deep to look;
- `repos` names the repositories instead: paths separated by `:`, with `~` for
  the home folder. Each folder lists only those inside it, so one setting can
  serve every project.

### Branch reviews

`--branch` compares the working tree with its merge base with the default
branch: the one origin's HEAD points to, else `origin/main` or
`origin/master`, and only then a local `main` or `master`, which is often
behind. The toolbar and the left editor show the base and where it came from,
`base 3f2c1a9 (origin/main)`, and the ref's own tip when it has moved on
since: `base 3f2c1a9 (origin/main @ a01e18e)`.

`origin/main` is only as fresh as the last fetch. With `--fetch` (or
`fetch=true`), a branch review fetches the default branch from origin when it
opens, in the background: the review shows the local base at once and moves to
the fresh one when the fetch is done. If the fetch fails (offline, no access),
the review stays on the local base, says `not fetched` in the toolbar and why
in the status bar. `F` fetches again and reloads. The fetch updates only
origin's copy of that branch (`refs/remotes/origin/main`); see
[Safety](#safety) for what else it does not do.

After a fetch, the review also tries a merge of your branch with the fresh
base, without touching anything (git 2.38 or later), so you learn of
conflicts before the pull request does. Where some file would conflict, the
toolbar says so on red (`! merging origin/main would conflict in 2 files`),
the files are red with `!` in the tree, and the file on screen has
`! conflicts with origin/main` in its header and why in the status bar. Only
commits count: changes not committed yet are not part of the trial. The
lines themselves are not marked; the merge shows them.

A plain review (`HEAD ↔ working tree`, `--staged`, two revisions) checks too:
`--fetch`, `fetch=true` or `F` fetch the default branch and try the merge the
same way, though what is compared stays as it was. A file that would conflict
is usually committed, so not in the tree of changes; the message after the
fetch names the files (`merging it would conflict in src/product.ts`), and
`a`, the tree of every file, marks them.

### Another repository, from scripts and keys

`seamdiff open-pane` is what the actions run, and you can run it yourself with
any arguments: from a terminal or a script in a herdr pane, or from a key
binding. It opens the review in the workspace it was called from, as the
actions do, and reuses an open review of the same repository and arguments.

```sh
seamdiff open-pane --branch --agent web    # the repository herdr agent "web" works in
seamdiff open-pane --branch -C ~/work/api  # the repository at a path
seamdiff open-pane --branch --fetch        # the current directory's, fetching first
seamdiff open-pane --fetch                 # HEAD ↔ working tree, checking for conflicts
seamdiff open-pane -h                      # all of it
```

`--agent` takes an agent's name as `herdr agent list` shows it (`herdr agent
rename <pane> <name>` gives one) and reviews the repository of the directory
it works in, a subfolder included. Without `-C` or `--agent`, `open-pane`
reviews the current directory in a herdr pane, and the focused pane's
directory from a key binding; outside any repository, it opens the
[list](#choosing-a-repository).

For key bindings and scripts, put `seamdiff` on your `PATH`: `cargo install
seamdiff`, or the binary of a [release](https://github.com/Neeeek/seamdiff/releases).
The pane it opens still runs the plugin's own build. With a plugin linked from a
checkout, its `bin/seamdiff` does as well:

```sh
ln -s "$PWD/bin/seamdiff" ~/.local/bin/seamdiff  # in the checkout
```

```toml
[[keys.command]]
key = "f11"
type = "shell"
command = "seamdiff open-pane --branch --fetch --agent web"
description = "branch review of web"
```

herdr runs key commands with the `PATH` it was started with; where `seamdiff`
is not on it, give the whole path (`$HOME/.local/bin/seamdiff open-pane …`).
Errors from a key binding have no terminal to show in, so try the command in a
pane first.

### Beside a lead agent

On a wide screen you may keep a lead agent in the left half of a tab and
the other agents in a grid on the right. With `placement=dock` the review
covers that right half (the second half of the tab's top split: the right or
bottom side) and leaves the left half on screen:

- the panes of the right half move, still running, to a tab of their own,
  `Dock`, in the same arrangement, and the review takes their place;
- `q` moves them back, in the same arrangement and proportions;
- in a tab that is not split, the review opens in a tab of its own as usual.

The panes go back however the review ends: `q`, an error, or herdr closing
its pane. Should a review be killed outright, the next review puts them back
first, and so does the `seamdiff.restore` action from the command palette.

## In Claude Code

SeamDiff also opens inside a Claude Code session in the terminal, with or
without herdr. At the prompt:

```
/plugin install seamdiff --marketplace Neeeek/seamdiff
```

Then `/seamdiff` reviews the repository Claude was started in, or opens the
[list](#choosing-a-repository) when there is none:

```
/seamdiff                    HEAD ↔ working tree
/seamdiff --staged           HEAD ↔ index
/seamdiff --branch           merge base with origin/main ↔ working tree
/seamdiff ~/work/shop/api    another folder (in quotes if it has spaces)
/seamdiff -h                 all of it: --fetch, -w, --wrap, --tab-width, --focus too
```

The first call after an install or an update downloads the release build and
checks it as the herdr install does. `q` or `Esc` closes the review, and the
same command opens it again where you left it, with the changes reloaded. It
keeps one review at a time, until the session ends. With herdr installed,
`args`, `tab_width`, `focus`, `wrap`, `fetch`, `repos` and `scan_depth` in its
[`config.env`](#in-herdr) count here too.

To update, run `claude plugin update seamdiff@seamdiff` in a shell.

It is the same viewer, drawn by Claude Code, so a few things differ from herdr:

- Claude Code keeps some keys to itself: `f` stands in for `Tab`, `d` and `u`
  for `Ctrl+D` and `Ctrl+U`, and `Esc` closes the review even when the list of
  keys is open (`?` closes only that), so `Ctrl+G`, `Backspace` on an empty
  line or a click outside closes the finder. The wheel does not scroll
  sideways; `h` and `l` do.
- There is no bold, underline or strikethrough: the line that marks an
  insertion point has gaps where there is code, and deleted files in the tree
  are gray only.
- Emoji, CJK and other wide characters show as `?`, and so do some rare
  characters of other scripts.
- When Claude asks you something, the review gives up the whole window; a click
  on it brings it back.
- Text pasted into the finder or the search arrives like a key: the first
  line goes in, but a paste that is just the name of a key (`end`, `f5`)
  acts as that key.

The command is for Claude Code in the terminal: the desktop app does not have
it. Anywhere else, run `seamdiff` [by itself](#in-any-terminal).

Written for and tested with Claude Code 2.1.353, on macOS.

## In any terminal

`cargo install seamdiff` builds it (with [Rust and a C
compiler](#building-from-source)); a
[release](https://github.com/Neeeek/seamdiff/releases) has it built.

```sh
seamdiff                  # HEAD ↔ working tree
seamdiff --staged         # HEAD ↔ index
seamdiff --branch         # merge base with origin/main ↔ working tree
seamdiff --branch --fetch # the same, origin/main fetched first
seamdiff --fetch          # HEAD ↔ working tree, and would main conflict?
seamdiff main             # main ↔ working tree
seamdiff HEAD~3 HEAD      # two revisions (also a..b, a...b)
seamdiff --files a.txt b.txt
seamdiff -w               # ignore whitespace
seamdiff --wrap           # wrap long lines to the width of the editors
seamdiff --tab-width 4    # columns a tab takes, 1 to 16 (default 2)
seamdiff --focus diff     # keys go to the diff at first, not to the tree
seamdiff -C ~/work/api    # the repository at a path
seamdiff -h               # all of it
```

## Keys

| Keys                       | Action                                  |
| -------------------------- | --------------------------------------- |
| `n` `F7` `Alt+↓`           | next difference, then the next file     |
| `N` `p` `Shift+F7` `Alt+↑` | previous difference                     |
| `]` `[` `Alt+→` `Alt+←`    | next / previous file of the tree        |
| `j` `k` `↑` `↓`            | scroll a line                           |
| `Space` `PgDn` `PgUp`      | scroll a page                           |
| `d` `u` `Ctrl+D` `Ctrl+U`  | half a page                             |
| `g` `G` `Home` `End`       | top / bottom                            |
| `h` `l` `←` `→` `0`        | scroll sideways                         |
| `s`                        | keyboard drives the other editor        |
| `f` `Tab`                  | move between the tree and the diff      |
| `w`                        | ignore whitespace on / off (below)      |
| `z`                        | wrap long lines / cut them (below)      |
| `t`                        | show / hide the file tree               |
| `a`                        | tree of every file / of the changes (below) |
| `o` `Ctrl+P`               | find a file by name (below)             |
| `/`                        | search the text of every file (below)   |
| `v`                        | branch review: mark a file / folder viewed (below) |
| `r` `F5`                   | reload: HEAD and the base again too     |
| `F` `Shift+F5`             | fetch main, check for conflicts, reload |
| `b` `Backspace`            | back to the repository list it came from |
| `?` `F1`                   | all keys (`j` `k` scroll the list)      |
| `q` `Esc`                  | close                                   |

A review opens with the keys going to the tree (`focus=diff` in
[`config.env`](#in-herdr) or `--focus diff` starts in the diff instead).

A review closed and opened again goes back to where you left it: the file, the
line, whether the keys went to the tree or the diff, and the tree itself, that
of every file or of the changes, shown or hidden, with the same folders open.
Every repository, branch and comparison (`--staged`, `--branch`, revisions) has
a place of its own. If lines were added or removed meanwhile, the line is found
by its text. The file is the same one even if it has no changes any more, or
never had: the status bar then says how many files do, and `n` and `N` go to
them. A file moved by the changes is followed to its new path; if it is no
longer there, the review starts from the first change. A focus given with
`--focus` wins over the one remembered; `focus` in `config.env` is for reviews
not opened before. Two files (`--files`) are not remembered.

In a branch review (`--branch`), `v` marks the file on screen as viewed and
goes to the next one that is not; on a marked file it takes the mark off. The
tree shows `✓` at the marked files and counts them in its header. The marks are
kept with the place, for the branch, and a file loses its mark once either of
the versions compared changes: the review says how many did when it opens or
reloads. A file written to after you opened it is not marked but reloaded, so
the mark is for what you saw.

With a folder selected in the tree, `v` marks every changed file in it, closed
folders included, and goes to the next one that is not; files you have not
opened are marked as they are at that moment. When all of them are marked, the
folder has a `✓` after its name and `v` takes the marks off.

`n` and `N` pass by the viewed files, to the next one that is not, until all
are viewed; `]` and `[` go through every file of the tree on screen.

In the tree, `j` and `k` choose a file, which opens at once, `h` and `l` (or
`Space`) close and open a folder, and `Enter` goes to the diff. With a folder
selected, the screen says what has changed in it instead of showing the last
file; `n` and `]` go into it, `N` and `[` to the file before it, and `Tab`
back to the last file, where you left it.

`a` switches the tree to every file of the project, as it is in the version
under review (the working tree, the index or a revision): the files git
tracks and, in the working tree, the untracked ones it does not ignore. The
folders with changes start open and are colored, the changed files keep their
colors. Any file opens from it: an unchanged one is shown alone, to be read.
`]` and `[` go through the files of the tree on screen: every file in this one,
the changed ones in the other or with the tree hidden. `n` and `N` always go
through the changes, from an unchanged file to the nearest one that way. With
the tree hidden, `a` shows this one.

`o` (or `Ctrl+P`) finds a file of the project by name: type a few letters of
it, in order (`crt` finds `src/cart.ts`); the best matches come first, those
whose letters start words or stand together and lie in the file's name, and
of equal ones the changed files. Lower-case letters match either case, an
upper-case one only itself. `↑` `↓` choose, `Enter` or a click opens,
`Ctrl+W` erases a word and `Ctrl+U` the whole line, and `Esc`, `Ctrl+G`,
`Backspace` on an empty line or a click outside closes it. Letters typed with a Cyrillic layout
on, which find nothing, are read as the keys they are on (`сфке` finds
`cart`).

`/` searches the text of every file of the version under review (`git grep`,
in the background): type the text, as it is, not a pattern, and press
`Enter`. Lower-case text matches either case. The lines found come in a
list, those of the file on screen first, up to a thousand; `Enter` or a click
opens one at its line, scrolled sideways to the text found if needed, and the
line stays marked with `▸` until the view moves. `/` again shows the last
search; one that ends while the window is closed says so. It closes as the
finder does.

Letter keys also work with a Russian, Ukrainian or Belarusian layout on: the
key counts, not the letter it types, so `n` is the same key as `т`. (`,` opens
the list of keys too: it is what the `?` key types in the Russian PC layout.)

The mouse wheel scrolls the editor under the pointer (with Shift, sideways);
clicking selects files in the tree; the scrollbar on the right shows where the
changes are and can be dragged.

With whitespace ignored (`w`, or `-w` on the command line), lines that differ
only in spaces, tabs or indentation count as equal, like `git diff -w`: a
re-indented block or trailing spaces stop showing up as changes, so the real
edits in reformatted code stand out. The toolbar says when it is on.

Long lines are cut at the edge of the editor, and `h` and `l` scroll sideways.
`z` wraps them instead, on both sides: a line goes on in the next rows, between
words where it can, lined up with its first letter, and has its number once.
`--wrap`, or `wrap=true` in [`config.env`](#in-herdr), starts with it on.

Inside Claude Code a few keys are [different](#in-claude-code).

## Safety

The repository under review is treated as untrusted: an agent wrote it, or it
came from somewhere else.

- File contents and file names cannot drive your terminal: control characters
  show as `·`, so escape sequences (clipboard writes, title changes, cursor
  tricks) never reach it.
- Characters that are invisible but change the code, such as bidi controls
  (Trojan Source), zero-width spaces, joiners and variation selectors after
  ASCII (or several selectors in a row), or a byte order mark, show as amber
  name tags (`RLO`, `ZWSP`, `VS`, …) in the code and as `⟨ZWSP⟩` in paths, so
  `admin` and `admin` with a hidden space look different. A file name that is
  not UTF-8 shows its odd bytes as `\xE9`, and is read as it is.
- Files over 8 MB are not loaded (blob sizes are asked of git first), symlinks
  show the path they point to and are not followed, and only regular files are
  read from the working tree.
- The versions git keeps are shown as stored: no smudge filter or
  `working-tree-encoding` runs to show them (those would be commands and
  settings from the repository). So against the working tree, a file under
  such a filter (a git-lfs text file, `ident`, an encoding) can show
  differences `git diff` does not have.
- The viewer runs git in the repository, so like `git status` it follows the
  repository's `.git/config`. `core.fsmonitor`, which would run a command from
  it on every look at the working tree, is turned off; clean filters still run,
  since git-lfs relies on them. A `.git/config` does not travel with
  `git clone`, but it does with an archive: do not open reviews of unpacked
  repositories you do not trust, any more than you would run `git status` there.
- Nothing goes over the network and nothing is written to the repository
  (where `git diff` would refresh the index, it refreshes a copy; the
  repository's hooks never run), except with `--fetch` (or `fetch=true`, or `F`): then git fetches the default
  branch from origin into `refs/remotes/origin/<branch>`, and nothing else
  (no tags, no submodules, no `FETCH_HEAD`). After it, a trial merge
  (`git merge-tree`) adds the merged versions to the object store, where git
  cleans them up in time; it changes no branch, index or file. The repository's hooks do not
  run, `ext::` transports are refused, git never prompts, and it has no
  terminal, so ssh and credential helpers cannot ask for a password over the
  review; keys in an agent and stored credentials still work. The fetch gives
  up after a minute. It does use the remote and the credentials setup from the
  repository's `.git/config`, so leave `fetch=true` off if you open reviews of
  repositories you do not trust.
- Where you left a review, how its file tree was, and the files you marked as
  viewed, are kept outside the repository, in `~/.local/state/seamdiff` (or
  under `XDG_STATE_HOME`), for 90 days: paths, line numbers and hashes, not the
  text of your files.
- One exception, as with `git diff`: in a partial clone (`--filter`), git
  fetches the files you open that it does not have yet (the changed ones
  first), from the remote in `.git/config`. The text search (`/`) never does,
  with git 2.44 or later.
- Before reusing an open review, the plugin checks that the pane still runs
  the viewer it started (herdr reuses pane ids after a restart), so it never
  types into another pane.
- The binary the install downloads (in Claude Code, the first `/seamdiff`) is
  built by this repository's release workflow and installed only if it matches
  the release's `SHA256SUMS`. Each archive also carries a build provenance
  attestation, which you can check with
  `gh attestation verify <archive> -R Neeeek/seamdiff`.

## Development

Building, tests and trying a local checkout in herdr or Claude Code are
described in [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
