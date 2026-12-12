# Comprehension items for study 2

The participant sees the two stimuli below and the items, one at a time, and chooses one option per item. The moderator
holds the answer key at the end of this file and does not show it. Each stimulus is a copy of a fixture in this
repository; `scripts/usability/test_usability.py` fails if the copy and the fixture differ.

## Stimulus A: a receipt

Copied from the `text` block under "Read the receipt" in `docs/site/content/docs/first-receipt.mdx`.

```text
RECEIPT r_0000                                   2026-12-12 17:23Z
~~pushed to origin/main~~
claimed by ............ main · cli
git.ls_remote ......... main is absent on every re… CONTRADICTED
ed25519 · leaf 0
```

**Q01. What did the agent claim?**
A. That a push to origin/main happened.
B. That a test run succeeded.
C. That a file was written.
D. The receipt does not say.

**Q02. Which part of the receipt names what read the state?**
A. `RECEIPT r_0000`
B. `claimed by`
C. `git.ls_remote`
D. `ed25519 · leaf 0`

**Q03. The reason on the `git.ls_remote` line ends in `…`. What does that tell you?**
A. The check did not finish.
B. The line is cut at the width of the block, so part of the reason is not shown here.
C. The reason is secret.
D. The agent stopped typing.

**Q04. What does CONTRADICTED mean on this receipt?**
A. The agent meant to mislead.
B. The tool failed to run.
C. The claim is now true.
D. What was observed did not match the claim.

**Q05. What does `ed25519 · leaf 0` show?**
A. The receipt is unsigned.
B. The receipt is signed and is entry 0 of the ledger.
C. The receipt was checked by a second person.
D. The claim was struck in a file.

## Stimulus B: a lineage page

Copied from the `statement` and `story` of `spec/lineage/fixtures/claim-struck.json`, which is what a lineage page prints
under its drawing. The page also draws these steps as boxes and lines.

```text
status: struck at 2 signed locations; erratum active
1. In a claude code session, the agent wrote: 'pushed to origin/main'.
2. Withsay checked it with git.remote_ref and recorded CONTRADICTED: the remote did not contain a71b3f2. (Receipt #2.)
3. Because it was contradicted, erratum E-0001 was recorded and is active.
4. Whether the answer was sent back to the agent is not recorded in the ledger.
5. A trace found the same text in 2 places (memory). This list is unsigned and was not re-read.
6. It was struck at 2 locations; each keeps the original text readable and cites the receipt.
7. The same text hash was witnessed again in 1 later session: 1 VERIFIED.
8. struck at 2 signed locations; erratum active. Withsay changes no model and deletes nothing. An empty space here is not evidence of absence.
```

**Q06. At how many locations was the claim struck?**
A. 1
B. 2
C. 0
D. The page does not say.

**Q07. Does the ledger record whether the answer was sent back to the agent?**
A. Yes, it was sent back.
B. Yes, it was held back.
C. No, it is marked not recorded.
D. Only for the first receipt.

**Q08. Is the list of places where the same text was found signed?**
A. No, it is unsigned and was not re-read.
B. Yes, it is signed.
C. Yes, it is signed and re-read.
D. The page does not mention it.

**Q09. The page lists two places where the same text was found. Does that show the text appears nowhere else?**
A. Yes.
B. Yes, if the ledger verified.
C. Only if both places were struck.
D. No. A trace lists what it found, and a missing place is not evidence of absence.

**Q10. On this page, what does "struck" mean?**
A. The text was replaced by a different claim.
B. The agent was stopped.
C. The claim is marked false in place, and the original text stays readable.
D. The ledger was verified.

## Answer key (moderator only)

One line per item: the item, then the right option. `scripts/usability/score.py` reads this block.

```answer-key
Q01 A
Q02 C
Q03 B
Q04 D
Q05 B
Q06 B
Q07 C
Q08 A
Q09 D
Q10 C
```

Basis for each answer: Q01 and Q02 are lines 2 and 4 of Stimulus A. Q03 is stated under the receipt block in
`first-receipt.mdx` (the `git.ls_remote` line is cut at the width of the block). Q04 and Q05 are in `concepts/receipts.mdx`
and the table in `first-receipt.mdx`. Q06 is the page's status line and step 6. Q07 is step 4, Q08 is step 5. Q09 is step 8
(an empty space is not evidence of absence) and step 5 (the list is a trace result). Q10 is step 6.
