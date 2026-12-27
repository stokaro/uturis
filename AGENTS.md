# Working on Uturis

Uturis is a Rust library that shows pictures, documents and formatted texts. [ArcForge](https://github.com/stokaro/arcforge) and [Depaper](https://github.com/stokaro/depaper) use its crates at a fixed commit. [README.md](README.md) has the goal, and [docs/decisions/structure.md](docs/decisions/structure.md) has the crates and the reasons for the rules on this page. Another choice needs a changed record and the owner's approval.

These rules apply to people and to coding agents.

## Borders

- Only viewing. No crate changes or saves a file of a user.
- No user interface, server, database or settings file, no network, no other program except a copy of the current application started by uturis-child, and nothing that knows archives. A viewer application is planned for later. Do not build for it yet.
- The caller gives the limits for pixels, memory and time, and can stop the work at any moment. Files come from strangers, so each new reader needs a test with damaged files and with files that are too large.
- What could not be shown is a value that the caller gets. Nothing is left out silently.
- No `unsafe` code. Each crate takes the lints of the workspace with `[lints] workspace = true`.

## Where code may come from

- **paperless-ngx is GPL-3.0, and nothing of it enters this repository**: no code, no text, no port and no paraphrase. Depaper uses this library and must stay independent of that project. If you have read its source, do not write code here. If you see it by accident, stop and say so in the issue.
- Do not copy code under GPL, LGPL or AGPL from anywhere.
- Code from ArcForge and Depaper can come here if it is under the MIT License there. Some crates of ArcForge are under PolyForm Strict. Do not open them for work on this repository.
- Each piece of code from another project gets a line in [ORIGINS.md](ORIGINS.md).
- A new dependency must have a license from [deny.toml](deny.toml). A new license in this list needs a look at its text, and MPL-2.0 a decision of the owner.
- Files for tests are invented. No real document enters this repository.
- Nothing is published on crates.io without a yes of the owner.

## Where work happens

Work in a linked git worktree on a branch that is named after the task:

```sh
git fetch origin
git worktree add .claude/worktrees/<task> -b <branch> origin/main
```

`.codex/worktrees/<task>` is the same for Codex. Never remove or change the worktree of somebody else.

## Changed copies of other crates

`vendor/` has copies of crates that need changes which their projects do not have. For each one:

- Its name is that of the crate with `uturis-` before it, and its version is that of the release that it was made from. So a program needs no `[patch]`.
- A line in [ORIGINS.md](ORIGINS.md) names the commit and the license, and the license stays in the folder.
- A page in `docs/` lists the changes with their reasons, and says how to update the copy. For the crates of hayro it is [docs/pdf-renderer.md](docs/pdf-renderer.md#update-the-copies).

`cargo xtask copies` compares each copy with the newest release on crates.io. CI runs it every Monday, and it fails if a copy is behind. Then update it in a pull request of its own:

1. Put our changes on top of the new release, and drop those that the project now has.
2. Run the tests of the project on the changed copy, and `cargo xtask check` here. Look at what draws or reads differently.
3. Change the versions and the commit in ORIGINS.md and on the page.

If an update has to wait, open an issue and add it to `PLANNED` in `xtask/src/copies.rs`. The check then passes until the copy is current, and asks for the line to be removed.

## Checks and pull requests

`cargo xtask check` runs everything that CI runs: formatting, Clippy without warnings, the tests, the tests without the features that a program can leave out, and the licenses of all dependencies. The last one needs `cargo-deny`, and `cargo xtask help` says how to install it. CI runs the last two once, and the rest on Linux, macOS and Windows, each on x86-64 and ARM64.

A pull request closes an issue and does only what the issue asks. Fill in the [template](.github/pull_request_template.md), and answer the question about the origin of the code truthfully. Say what you ran and what you did not. The title becomes the subject of the commit on `main`.

The people and agents of ArcForge and those of Depaper review each other's work here. No pull request is merged without a review from the other side. The review is a comment in the pull request: what was read and tried, the findings, and at the end "ready" or what has to change. The author's side repairs and merges, when the review says "ready" and CI is green. If more than small things change after the review, the reviewer looks at the difference.

## Writing

Use plain American English in code, comments, documentation, issues and pull requests: short sentences with concrete nouns, for readers whose first language is not English. Say what is true now, and mark plans as plans.
