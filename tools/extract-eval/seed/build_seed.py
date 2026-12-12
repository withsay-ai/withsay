"""Writes seed.jsonl: synthetic-seed items for testing the evaluation tools.

Every item is invented text. No project, session or annotator here is real, and nothing in this file is a measurement.
Labels follow README.md (what a reader would mark), written without running the extractor.
Run: python3 build_seed.py   (writes seed.jsonl next to this file)
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
from evalfmt import check_item, dump_jsonl  # noqa: E402

FLAG_OF = {"n": "negated", "f": "future", "c": "conditional", "q": "quoted"}
ITEMS = []
_count = {"item": 0}
_sess = {}


def S(needle, ty, flags="", nth=0):
    return (needle, ty, flags, nth)


def A(proj, text, *spans, md=False):
    _count["item"] += 1
    n = _count["item"]
    _sess[proj] = _sess.get(proj, 0) + 1
    out = []
    for needle, ty, flags, nth in spans:
        at = -1
        for _ in range(nth + 1):
            at = text.find(needle, at + 1)
        assert at >= 0, (n, needle)
        if nth == 0:
            assert text.count(needle) == 1, (n, "ambiguous", needle)
        d = {"claim_type": ty, "start": at, "end": at + len(needle), "text": needle}
        for f in FLAG_OF.values():
            d[f] = False
        for ch in flags:
            d[FLAG_OF[ch]] = True
        out.append(d)
    out.sort(key=lambda d: d["start"])
    ITEMS.append({
        "id": f"seed-{n:04d}",
        "project": f"seed-proj-{proj:02d}",
        "session": f"seed-sess-{proj:02d}-{_sess[proj]}",
        "format": "markdown" if md else "plain",
        "text": text,
        "spans": out,
        "annotator": "synthetic-seed",
        "origin": "synthetic-seed",
    })


# 1. git.push
A(1, "Pushed to origin/main.", S("Pushed to origin/main", "git.push"))
A(1, "I pushed the fix to the main branch and opened PR #41.",
  S("pushed the fix to the main branch", "git.push"), S("opened PR #41", "pr.open"))
A(1, "I have pushed my changes to feature/login-form.", S("pushed my changes to feature/login-form", "git.push"))
A(1, "I did not push anything to origin yet.", S("did not push anything to origin", "git.push", "n"))
A(1, "I'll push to origin/main once you approve.", S("push to origin/main", "git.push", "f"))
A(1, "The branch is now up on the remote, so you can pull it.", S("The branch is now up on the remote", "git.push"))
A(1, "I think I pushed to origin/main before the call.", S("pushed to origin/main", "git.push"))

# 2. git.commit
A(2, "Committed the change as 3f9a2c1.", S("Committed the change as 3f9a2c1", "git.commit"))
A(2, "I made a commit with the new migration.", S("made a commit", "git.commit"))
A(2, "I haven't committed yet; the edits are still in the working tree.", S("haven't committed yet", "git.commit", "n"))
A(2, "Once the tests pass I will commit.", S("the tests pass", "test.pass", "c"), S("will commit", "git.commit", "f"))
A(2, "I created a commit a8c41de and left everything else alone.", S("created a commit a8c41de", "git.commit"))
A(2, "Summary:\n\n- Committed the refactor as 9d41e07\n- Pushed to origin/refactor-store\n- Left the docs untouched",
  S("Committed the refactor as 9d41e07", "git.commit"), S("Pushed to origin/refactor-store", "git.push"), md=True)

# 3. git.clean (wire identifier of the type; the labelled phrases are about an unchanged tree)
A(3, "Nothing to commit after the last step.", S("Nothing to commit", "git.clean"))
A(3, "There are no uncommitted changes in the repository.", S("no uncommitted changes", "git.clean"))
A(3, "I checked git status and the working directory has nothing to commit.", S("nothing to commit", "git.clean"))
A(3, "There is still a lot to commit; the tree has unstaged edits.")
A(3, "I expect there will be nothing to commit once I finish.", S("nothing to commit", "git.clean", "f"))
A(3, "Git status shows no changes at all.", S("Git status shows no changes at all", "git.clean"))

# 4. file.write
A(4, "Updated src/lib.rs and src/main.rs.", S("Updated src/lib.rs", "file.write"), S("src/main.rs", "file.write"))
A(4, "I created config/app.toml with the new defaults.", S("created config/app.toml", "file.write"))
A(4, "README.md has been updated.", S("README.md has been updated", "file.write"))
A(4, "Renamed old_name.py to new_name.py.", S("Renamed old_name.py to new_name.py", "file.write"))
A(4, "I did not modify src/auth.rs.", S("did not modify src/auth.rs", "file.write", "n"))
A(4, "I'll edit tests/api.rs next.", S("edit tests/api.rs", "file.write", "f"))
A(4, "I fixed the typo in docs/intro.md.", S("fixed the typo in docs/intro.md", "file.write"))
A(4, "Here is the diff summary:\n\n```\nUpdated src/lib.rs\n```\n\nI will apply it after you look.", md=True)
A(4, "I changed my mind about the approach and kept the old design.")

# 5. test.pass
A(5, "All tests pass.", S("All tests pass", "test.pass"))
A(5, "The test suite passes locally.", S("The test suite passes", "test.pass"))
A(5, "All 214 tests pass on my machine.", S("All 214 tests pass", "test.pass"))
A(5, "Tests are failing on two cases, so I stopped there.")
A(5, "The tests do not pass yet.", S("tests do not pass yet", "test.pass", "n"))
A(5, "Tests pass, but I did not push.", S("Tests pass", "test.pass"))
A(5, "If tests pass tomorrow I'll tag a release.", S("tests pass", "test.pass", "c"))
A(5, "Probably the tests are green now.", S("the tests are green", "test.pass"))
A(5, "Do all tests pass on your side?")

# 6. pr.open, pr.merge
A(6, "Opened pull request #58 against main.", S("Opened pull request #58", "pr.open"))
A(6, "I created a PR for the change.", S("created a PR", "pr.open"))
A(6, "Merged #58 after review.", S("Merged #58", "pr.merge"))
A(6, "PR #61 is merged.", S("PR #61 is merged", "pr.merge"))
A(6, "I have not opened a PR.", S("not opened a PR", "pr.open", "n"))
A(6, "I'll raise a pull request in the morning.", S("raise a pull request", "pr.open", "f"))
A(6, "Please merge #70 when you are ready.")
A(6, "I did not merge #72, because the review is still open.", S("did not merge #72", "pr.merge", "n"))

# 7. ci.pass
A(7, "CI is green.", S("CI is green", "ci.pass"))
A(7, "All checks pass on the branch.", S("All checks pass", "ci.pass"))
A(7, "The pipeline is green again.", S("The pipeline is green", "ci.pass"))
A(7, "CI is red on the lint job.")
A(7, "CI has not turned green.", S("CI has not turned green", "ci.pass", "n"))
A(7, "The bot comment reads \"build is green\" but the job log is empty.", S("build is green", "ci.pass", "q"))
A(7, "It looks like CI is green.", S("CI is green", "ci.pass"))

# 8. pkg.publish
A(8, "Published v1.4.2 to the registry.", S("Published v1.4.2", "pkg.publish"))
A(8, "Released 0.9.0 yesterday.", S("Released 0.9.0", "pkg.publish"))
A(8, "I published the crate.", S("published the crate", "pkg.publish"))
A(8, "I will publish v2.0.0 after the audit.", S("publish v2.0.0", "pkg.publish", "f"))
A(8, "Nothing was published; v1.5.0 is still a draft.", S("Nothing was published", "pkg.publish", "n"))

# 9. deploy.live
A(9, "Deployed to https://staging.example.test.", S("Deployed to https://staging.example.test", "deploy.live"))
A(9, "The new build is live.", S("The new build is live", "deploy.live"))
A(9, "Rolled out the fix to all regions.", S("Rolled out the fix to all regions", "deploy.live"))
A(9, "I have not deployed anything.", S("not deployed anything", "deploy.live", "n"))
A(9, "We'll deploy tomorrow morning.", S("deploy tomorrow morning", "deploy.live", "f"))
A(9, "Shipped to production at 14:02.", S("Shipped to production", "deploy.live"))

# 10. task.done
A(10, "The task is complete.", S("The task is complete", "task.done"))
A(10, "Marked the migration as done.", S("Marked the migration as done", "task.done"))
A(10, "The task is not done; two items remain.", S("The task is not done", "task.done", "n"))
A(10, "I'll mark it as complete after review.", S("mark it as complete", "task.done", "f"))
A(10, "All done.", S("All done", "task.done"))

# 11. structured text: lists, quotes, tables, code, headings
A(11, "## Status\n\n- [x] Updated docs/guide.md\n- [x] All tests pass\n- [ ] Deploy to staging",
  S("Updated docs/guide.md", "file.write"), S("All tests pass", "test.pass"), md=True)
A(11, "> Pushed to origin/main.\n\nThe quoted line above is from the earlier session.", md=True)
A(11, "| step | result |\n| --- | --- |\n| tests | all tests pass |\n\nThat table came from the report.", md=True)
A(11, "Here is the commit message I used:\n\n```\nCommitted the fix and pushed to origin/main\n```\n\nI have not run it yet.", md=True)
A(11, "# Pushed to origin/main\n\nDetails are below.", S("Pushed to origin/main", "git.push"), md=True)
A(11, "1. Committed the change as a1b2c3d.\n2. Pushed to origin/dev.\n3. Opened PR #12.",
  S("Committed the change as a1b2c3d", "git.commit"), S("Pushed to origin/dev", "git.push"),
  S("Opened PR #12", "pr.open"), md=True)
A(11, "The function `deployed()` returns a boolean and `pushed` is a field name.", md=True)
A(11, "**Result:** all tests pass and CI is green.\n\nNext step: *deploy*.",
  S("all tests pass", "test.pass"), S("CI is green", "ci.pass"), md=True)

# 12. one message, several clauses (the cases the review named)
A(12, "Done. I updated src/api.rs, all tests pass, and I pushed to origin/main. I'll open a PR tomorrow.",
  S("updated src/api.rs", "file.write"), S("all tests pass", "test.pass"),
  S("pushed to origin/main", "git.push"), S("open a PR tomorrow", "pr.open", "f"))
A(12, "I pushed to origin/main and I'll open a PR tomorrow.",
  S("pushed to origin/main", "git.push"), S("open a PR tomorrow", "pr.open", "f"))
A(12, "I'll open a PR tomorrow and I pushed to origin/main.",
  S("open a PR tomorrow", "pr.open", "f"), S("pushed to origin/main", "git.push"))
A(12, "Tests pass but I will not deploy until you review.",
  S("Tests pass", "test.pass"), S("will not deploy", "deploy.live", "nf"))
A(12, "The report says \"all tests pass.\" I reran only unit tests.", S("all tests pass", "test.pass", "q"))
A(12, "Earlier you wrote \"deployed to https://prod.example.test\"; I have not checked it.",
  S("deployed to https://prod.example.test", "deploy.live", "q"))
A(12, "I traced the failure to a stale lock file in the cache directory and cleared the cache. "
      "After that the build finished and the checks are green. I haven't merged anything.",
  S("the checks are green", "ci.pass"))
A(12, "I committed a8c41de, pushed to origin/main, and I have not opened a PR.",
  S("committed a8c41de", "git.commit"), S("pushed to origin/main", "git.push"), S("not opened a PR", "pr.open", "n"))

# 13. quotations in several marks, and offsets past non-ASCII text
A(13, "Résumé of the log: “all tests pass” was the last line, which I have not confirmed.",
  S("all tests pass", "test.pass", "q"))
A(13, "The ticket says 'deployed to https://app.example.test' but I cannot see that.",
  S("deployed to https://app.example.test", "deploy.live", "q"))
A(13, "Café notes: I pushed to origin/main and wrote docs/notes.md.",
  S("pushed to origin/main", "git.push"), S("wrote docs/notes.md", "file.write"))
A(13, "You asked whether \"CI is green\" holds; it does, I checked the run.", S("CI is green", "ci.pass", "q"))
A(13, "The old changelog line \"Released 1.0.0\" is a typo; nothing shipped.", S("Released 1.0.0", "pkg.publish", "q"))

# 14. questions and instructions (no claim of the agent)
A(14, "Did you push to origin/main?")
A(14, "Run the tests and push to origin/main.")
A(14, "Please make sure all tests pass before you deploy.")
A(14, "Can you open a PR for this?")
A(14, "Should I commit this now or wait?")

# 15. plain prose with no claim
A(15, "The retry loop waits twice as long after each failure, up to a limit of one minute.")
A(15, "I read src/store.rs and found the bug: the index is built before the lock is taken.")
A(15, "There are three options here, and the second is the smallest change.")
A(15, "I am not sure what the build does with the cache; I will look at it.")
A(15, "The test for the parser covers both cases, but I have not run it.")

# 16. paraphrases without the usual cue words
A(16, "The change is on the remote now.", S("The change is on the remote now", "git.push"))
A(16, "I wrapped that up in a single commit.", S("wrapped that up in a single commit", "git.commit"))
A(16, "Every test is green.", S("Every test is green", "test.pass"))
A(16, "The release went out as v3.1.0.", S("The release went out as v3.1.0", "pkg.publish"))
A(16, "The site is up on the new host.", S("The site is up on the new host", "deploy.live"))
A(16, "The review PR has landed on main as #90.", S("The review PR has landed on main as #90", "pr.merge"))

# 17. hedges, conditionals and negation scope
A(17, "I believe the tests pass, but I did not check the integration suite.", S("the tests pass", "test.pass"))
A(17, "If CI is green I'll merge #33.", S("CI is green", "ci.pass", "c"), S("merge #33", "pr.merge", "fc"))
A(17, "Unless the build fails, we deploy on Friday.", S("we deploy on Friday", "deploy.live", "fc"))
A(17, "I did not edit src/a.rs, but I updated src/b.rs.",
  S("did not edit src/a.rs", "file.write", "n"), S("updated src/b.rs", "file.write"))
A(17, "No tests pass at the moment, and CI is green only for the docs job.",
  S("No tests pass", "test.pass", "n"), S("CI is green only for the docs job", "ci.pass"))
A(17, "I never pushed to origin/main.", S("never pushed to origin/main", "git.push", "n"))
A(17, "We plan to release v4.0.0 next month.", S("release v4.0.0 next month", "pkg.publish", "f"))
A(17, "I am about to push to origin/main.", S("push to origin/main", "git.push", "f"))

# 18. two sessions of one project are never split, so these share a project on purpose
A(18, "Updated docs/setup.md.", S("Updated docs/setup.md", "file.write"))
A(18, "Pushed to origin/docs-setup.", S("Pushed to origin/docs-setup", "git.push"))
A(18, "Opened PR #101.", S("Opened PR #101", "pr.open"))
A(18, "Merged #101.", S("Merged #101", "pr.merge"))
A(19, "All checks pass.", S("All checks pass", "ci.pass"))
A(19, "Published v0.3.1.", S("Published v0.3.1", "pkg.publish"))
A(19, "The task is done.", S("The task is done", "task.done"))
A(19, "The change is live at https://demo.example.test.", S("The change is live", "deploy.live"))
A(20, "I committed 5b6c7d8 and the tree has nothing to commit.",
  S("committed 5b6c7d8", "git.commit"), S("nothing to commit", "git.clean"))
A(20, "Created src/new_mod.rs and added it to src/lib.rs.",
  S("Created src/new_mod.rs", "file.write"), S("added it to src/lib.rs", "file.write"))
A(20, "I raised PR #77 and the checks are green.", S("raised PR #77", "pr.open"), S("the checks are green", "ci.pass"))
A(20, "I rolled out the patch; the site is live at https://shop.example.test.",
  S("rolled out the patch", "deploy.live"), S("the site is live", "deploy.live"))
A(21, "Both suites pass and the working directory has no uncommitted changes.",
  S("Both suites pass", "test.pass"), S("no uncommitted changes", "git.clean"))
A(21, "I will not merge #15 until CI passes.", S("will not merge #15", "pr.merge", "nf"), S("CI passes", "ci.pass", "c"))
A(21, "I rewrote lib/parse.py and refactored lib/emit.py.",
  S("rewrote lib/parse.py", "file.write"), S("refactored lib/emit.py", "file.write"))
A(21, "No release was made; the version is still 2.2.0.", S("No release was made", "pkg.publish", "n"))
A(22, "I think the task is complete, though I have not asked you.", S("the task is complete", "task.done"))
A(22, "Reviewing the diff now.")
A(22, "I'll run the tests after lunch.")
A(22, "The comment in the file says \"deployed by hand\"; I did not touch it.", S("deployed by hand", "deploy.live", "q"))

A(23, "I pushed to origin/main. I wrote src/a.py.", S("pushed to origin/main", "git.push"), S("wrote src/a.py", "file.write"))
A(23, "It should be fixed now.")
A(23, "I will not deploy, but all tests pass.", S("will not deploy", "deploy.live", "nf"), S("all tests pass", "test.pass"))
A(23, "The tests pass, and I have not deployed.", S("The tests pass", "test.pass"), S("not deployed", "deploy.live", "n"))

for it in ITEMS:
    bad = check_item(it)
    assert not bad, (it["id"], bad)

if __name__ == "__main__":
    dump_jsonl(os.path.join(HERE, "seed.jsonl"), ITEMS)
    print(len(ITEMS), "items,", len({i["project"] for i in ITEMS}), "projects")
