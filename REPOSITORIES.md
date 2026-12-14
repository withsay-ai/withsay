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

## Who owns what

A fact that shows up in more than one place has one owner. Change it there, then update the copies.

| Fact | Owned by | Copies and their check |
| --- | --- | --- |
| Commands of the first-receipt lab | `docs/site/content/docs/first-receipt.mdx` | the block in `README.md`: `python3 scripts/usability/lab_block.py --check README.md` |
| Version labels and milestone names | the manifests, and the tables in `REFERENCE.md` | `python3 scripts/versions.py --check`; the generated docs page: `python3 docs/site/scripts/compat.py --check` |
| Receipt and ledger formats | [`spec/`](spec/README.md) | the Rust writer and the Node verifier, held by their tests |
| Behaviour of public interfaces | `docs/design/` | code comments and tests cite its sections |
| Benchmark protocol, cohorts and decisions | `tools/` | core reads them and does not edit them |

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

Before you commit a pin, look at what core reads from that repository. A docs pin can change the first-receipt page, which changes the lab block in `README.md` in the same commit. An examples pin can add or rename an example, which needs the CI matrix and a docs recording. Check again:

```sh
git submodule status                                    # no line starts with + or -
python3 scripts/versions.py --check
python3 scripts/usability/lab_block.py --check README.md
```

To undo a pin update, revert the core commit and run `git submodule update --init --recursive`. This keeps the companion history intact.

## Release checks

Run these from core at the commit you intend to tag, with its pinned submodules. The dry run builds with cargo. It leaves out the wheel without the `build` and `hatchling` modules, and the npm archive without `node_modules` in `clients/typescript`; the install check needs both.

```sh
python3 scripts/versions.py --check && python3 scripts/test_versions.py
python3 scripts/usability/lab_block.py --check README.md
python3 scripts/release/test_release.py
dist=$(mktemp -d)
sh scripts/release/dry_run.sh --out "$dist"
sh scripts/release/clean_install.sh "$dist"/withsay-dry-run-*.tar.gz "$dist"/*.whl "$dist"/*.tgz
```

Before switching writers, rehearse going back. `ROOT` is a directory whose `.withsay` journal the old binary wrote, with its keys in `WITHSAY_KEY_DIR`; the script writes to copies only. While no release is published, the old binary is a build of the commit you would go back to.

```sh
WITHSAY_KEY_DIR=KEYS sh scripts/release/rollback_rehearsal.sh NEW_BINARY OLD_BINARY ROOT
```

The release gate compares a release decision with the built files, and exits 1 when the decision does not allow them. How to make a decision is written at the top of [`release.yml`](.github/workflows/release.yml).

```sh
python3 scripts/release/check_candidate.py --dist "$dist" --decision release-decision.json
```

The gate is a consistency check, not an authorization: anyone who can set repository variables can pass it.

A dry run uploads, signs and publishes nothing. What happens when a tag is pushed, and what must be set up before anything is signed or published, is written at the top of [`release.yml`](.github/workflows/release.yml). Only a maintainer pushes a tag.

## Check and publish the site

The Pages workflow builds the revisions pinned in core. It combines `docs/website/` at the root with `docs/site/out/` under `docs/`. The build and budget checks run independently of deployment. To publish from this repository, a maintainer must configure GitHub Pages for GitHub Actions, set the repository variable `WITHSAY_PAGES_ENABLED` to `true` and run the Pages workflow. Check the published URL before changing external links.
