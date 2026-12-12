# Usability protocol: first receipt, and reading a receipt and a lineage page

Status: materials for two studies the owner runs. Nothing in this directory records a session. `SHEET.csv` holds a
header and no rows. Until the owner has run sessions and filled the sheet, no statement about how people fare with the
tool is supported by this repository.

What a machine can measure is measured separately: `scripts/usability/first_receipt_timer.py` runs the commands of
`docs/site/content/docs/first-receipt.mdx` and times them. It involves no participant and says nothing about a person.

## 1. The two studies

| | Study 1: first receipt | Study 2: reading |
| --- | --- | --- |
| Question | Does a first-time user, with the page as the only guide, reach a first receipt, and how long does it take? | After reading a receipt and a lineage page, do users answer comprehension items with the key? |
| Participants | Ten | Ten, different people from study 1 |
| Threshold the owner set | A receipt on the screen within five minutes of the participant's start | None set in advance; the share correct is reported with its count |
| Materials | `first-receipt.mdx`, a prepared machine | Stimuli A and B and items Q01 to Q10 in `QUESTIONS.md`, printed |
| Sheet tasks | `first_receipt` | `receipt_page`, `lineage_page`, `Q01` to `Q10` |

The five-minute threshold is the owner's criterion for scoring study 1. It is not a property of the tool, and no
document may state a time as one. A result is a count of participants and a median, with `n`.

## 2. Recruitment

Include a person who:

- uses a terminal and git in their work or study, at least weekly;
- has not used withsay, has not read its documentation, and has not seen this protocol's materials;
- agrees to the text in `CONSENT.md`.

Exclude a person who works on withsay, who has a business relationship with the owner, or who took part in the other
study. Record how each participant was found and a one-line description of their background (role and years of
terminal use), against the participant code, in a file kept apart from the sheet. Aim for a mix of backgrounds; do not
recruit people expected to do well. Ten is the planned `n`. If fewer complete, the score reports the `n` it has.

## 3. Setup

Study 1: a computer with `git` 2.28 or newer (name and email set), a terminal, a browser, and a built `withsay` on the
`PATH`. The binary is built before the participant arrives, because nothing is published and a source build has its own
duration and failure modes. If the owner wants the build measured, add a separate task row named in the sheet's notes
and report it apart from `first_receipt`; this sheet does not score it. The page is open in the browser. The scratch
directory does not exist. The home directory is a fresh account or a directory chosen with `HOME` set, so the session
touches no real key or settings.

Study 2: Stimulus A and Stimulus B from `QUESTIONS.md`, printed, and the items on separate sheets, one per page. The
answer key is not on the table.

## 4. What the moderator reads

Read each block word for word. Do not add to it.

Opening, both studies:

> Thank you for coming. We are testing a page and the wording of a tool, not you. Nothing you do is a wrong answer. You
> can stop at any time and you do not need to say why. I will not be able to help you with the task, but I will answer
> questions about the session itself. Please say aloud what you are thinking as you go. Do you have any questions
> before we start?

Study 1, before the task:

> This is a page that lists commands. Using only this page, please get to the point where the tool shows you a receipt.
> I will tell you when the page has done what you came for. Start when you are ready, and tell me when you begin.

Study 2, before the reading task:

> Here is a printed page. Read it as long as you like. When you are done, I will give you questions about it, one at a
> time. You may look back at the page while you answer.

When a participant asks for help in study 1:

> I can't help with the task. What would you try next?

When a participant has been silent for two minutes:

> What are you looking at right now?

Closing, both studies:

> That is the end. Thank you. Is there anything on the page that you expected to find and did not?

## 5. What is recorded, and when

All of it goes in `SHEET.csv`, one row per participant per task. The columns are:

| Column | Meaning |
| --- | --- |
| `participant` | The code the moderator wrote on the consent page (`P01`, `P02`). Never a name. |
| `study` | `1` or `2`. |
| `task` | `first_receipt` for study 1. `receipt_page` and `lineage_page` for the two reading tasks; `Q01` to `Q10` for the items. |
| `start`, `end` | ISO 8601 times in UTC, for example `2026-01-15T10:02:10Z`. Study 1: `start` is when the participant says they begin; `end` is when a block starting `RECEIPT` is on the screen. A reading task may leave both empty. |
| `completed` | `yes` when the participant reached the end of the task unaided or after help; `no` when it stopped for any reason. Item rows leave it empty. |
| `errors` | A whole number: commands that exited with a code the page does not expect, plus every time the participant says they do not understand what they see. The moderator lists each in the notes kept apart from the sheet. Item rows leave it `0`. |
| `help_asked` | `yes` if the participant asked the moderator for help with the task at any point, otherwise `no`. |
| `answer` | For an item row, the letter chosen (`A` to `D`), or empty if the participant declined. Other rows leave it empty. |
| `quote` | At most one sentence the participant said, word for word, that the moderator wants to keep. May be empty. |

Item rows set `completed` and `help_asked` to empty, `errors` to `0`, and leave `start` and `end` empty. The scorer
requires `completed`, `help_asked` and `errors` only on the non-item rows; it reads item rows for `answer`.

Record the time from a clock the moderator reads, not from the participant. Do not correct a row afterwards. If a
row was wrong, add a line to the notes file saying which and why, and leave the row as it was written. The two
exceptions are in sections 6 and 8, and each leaves a line in the notes.

## 6. What stops a session

Stop the session, thank the participant, and record `completed` as `no` for the open task, when:

- the participant says they want to stop, or the moderator sees distress;
- study 1: fifteen minutes have elapsed since `start` without a receipt on the screen;
- a command would act on anything outside the scratch directory (it should not; if it does, stop and tell the owner);
- the machine or the page fails in a way unrelated to what is being studied (note it; the task is excluded from
  the score: copy the sheet, delete that participant's rows for the task from the copy, score the copy, and write why in
  the notes. The original sheet is not edited).

Do not stop a participant who is slow but moving.

## 7. How a result is scored

`python3 scripts/usability/score.py` reads `SHEET.csv` and the answer key in `QUESTIONS.md`.

Study 1 reports, each with its count and the participant count `n`:

- how many completed;
- how many completed within the limit (300 seconds, change with `--limit`), and how many of those asked for no help;
- the median seconds of those who completed, with how many that is.

Study 2 reports the number of items answered with the key out of the items scored, overall and per item. A blank
answer counts as not correct and is counted in its own line.

Shares are cut to one decimal place and never rounded up, and each is printed beside its fraction. The scorer states
`n` and does not extend a result to people who are not in the sheet. A sheet with no rows prints `n = 0` and no rate.
If `n` is below the planned ten, say so wherever a figure is quoted.

A result from this protocol describes the participants in the sheet, the page and the binary as they were on the day.
It does not say how the tool works for anyone else, and it does not make a time a property of the tool.

## 8. After the sessions

Keep the sheet, the notes file and the consent pages as the consent text says. If a participant withdraws, delete
their rows from the sheet and say so in the notes. Report the `n`, the date, the page's `page_sha256` and the binary's
version from the same day's `first-receipt-run.json`, so a later reader can see which page and binary were used.

## 9. What stays with the owner

Recruiting the people, holding the sessions, counsel's review of `CONSENT.md`, the choice of where records are kept,
any payment to participants, and deciding what the results mean for the page or the tool.
