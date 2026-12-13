# Working across Withsay repositories

[Core](https://github.com/withsay-ai/withsay) pins a tested revision of each companion repository. A specific core commit selects one combination of code, documentation, examples and evaluation tools.

| Workspace path | Repository | What to change here |
| --- | --- | --- |
| `crates/`, `clients/`, `plugins/`, `xtask/` | [withsay](https://github.com/withsay-ai/withsay) | Rust workspace, CLI, Python and TypeScript clients, adapters and plugins |
| `spec/`, `scripts/`, `.github/workflows/` | [withsay](https://github.com/withsay-ai/withsay) | Formats, conformance cases, usability checks, CI, releases and site assembly |
| `docs/` | [withsay-docs](https://github.com/withsay-ai/withsay-docs) | Book, design documents, operations, user studies, website and documentation app |
| `examples/` | [withsay-examples](https://github.com/withsay-ai/withsay-examples) | Runnable examples, stories and recording generator |
| `tools/` | [withsay-bench](https://github.com/withsay-ai/withsay-bench) | Extraction evaluation data and scripts, live-store checks and result collection |
| Shared on GitHub | [.github](https://github.com/withsay-ai/.github) | Default issue forms, pull request template and community guidance |

The Rust evaluation binary lives alongside the extractor in `crates/withsay-extract/examples/eval.rs`. The examples load the checked-out SDKs, and both the Rust tests and evaluation scripts read design or documentation files.

## Get the full workspace

```sh
git clone --recurse-submodules https://github.com/withsay-ai/withsay.git
cd withsay
git submodule status
cargo build --locked -p withsay-cli
```

Use Git for the full workspace. A source archive omits submodule contents. For a plain clone or after pulling new pins, run the following from core with your work committed or stashed in each affected repository.

```sh
git submodule sync --recursive
git submodule update --init --recursive
```

When upgrading from before the split, a fresh recursive clone avoids collisions with old dependency directories. Keep any existing checkout until you have saved local work. The [pre-split tree](https://github.com/withsay-ai/withsay/tree/7d1c1d76fbce31ce5dae5f28a5341de6ec95509c) and its history remain in core. For earlier changes to a moved file, use its original path with that commit, such as `git log 7d1c1d7 -- docs/site/package.json`.

## Change a companion repository

1. Start a branch inside the relevant submodule, for example `git -C examples switch -c update-example`. Submodules start at a detached commit. Make and commit changes inside that repository.
2. Test from the workspace root using [CONTRIBUTING.md](CONTRIBUTING.md). Link related pull requests. A new example also needs a core CI matrix entry and a recording in the docs repository.
3. After the companion change is merged, pin its reviewed commit in a core branch. Replace the placeholder below with the full merged commit ID. Make sure that commit is reachable on the companion's public main branch.
4. Commit the updated pins together with any dependent core changes and run core CI. Only the commits recorded by core are used on a clean clone.

```sh
git -C examples fetch origin main
git -C examples switch --detach MERGED_COMMIT_ID
git diff --submodule=log
git add examples
git commit -m "Use reviewed examples revision"
```

To undo a pin update, revert the core commit and run `git submodule update --init --recursive`. This keeps the companion history intact.

## Check and publish the site

The Pages workflow builds the revisions pinned in core. It combines `docs/website/` at the root with `docs/site/out/` under `docs/`. The build and budget checks run independently of deployment. To publish from this repository, a maintainer must configure GitHub Pages for GitHub Actions, set the repository variable `WITHSAY_PAGES_ENABLED` to `true` and run the Pages workflow. Check the published URL before changing external links.
