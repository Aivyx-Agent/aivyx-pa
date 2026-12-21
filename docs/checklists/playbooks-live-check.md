# Playbooks live check (A28, Task B6)

Run in a throwaway instance (dev-run environment: isolated HOME, XDG and
runtime dirs under `.dev-run/`, llama-server on 127.0.0.1:8090 with
Qwen3.8-27B (Q4_K_XL), `aivyx-pa daemon run`, debug build, default
autonomy: `confirm_destructive = true`, `sandbox` access).
Run 2026-12-21 on `feat/playbooks`; the Studio items are still open (the
Studio's port was taken on the test machine, and they need a browser).
Turns used `--headless`; the approval used the daemon chat (`aivyx-pa`
with the daemon running) under a pseudo-terminal, since `--headless`
refuses anything that needs approval.

## Freeze

- [x] Session where the agent wrote a file and read it: `--headless "Use
      fs.write to create the file notes/frozen.txt containing exactly the
      line: playbook live check. Then use shell.exec to run: cat
      notes/frozen.txt ..."`. Calls: `fs.write {"content":"playbook live
      check","path":"notes/frozen.txt"}` (completed, verified), then
      `shell.exec {"cmd":"cat notes/frozen.txt"}` (completed). Standard
      error began `aivyx-pa --headless: session 201ee487-…`.
      (Fixed during this check: before, no terminal surface showed a
      session id, so `freeze --session` had nothing to take; `--headless`
      now prints it.)
- [x] `playbook freeze --session <id> --last 2 --out write-and-read`:
      "Draft saved to …/playbooks/write-and-read.toml. Every step's check
      is "TODO": …". The draft has `unattended = false`, two steps
      (`fs.write`, `shell.exec`) with the inputs as the model wrote them,
      minus the loop's `confirmed` key, each `check = "TODO"`.
- [x] Freezing again to the same name: "a playbook named "write-and-read"
      already exists", exit 1; the draft is unchanged.
- [x] `playbook list` shows `write-and-read` with `problem: step 1: the
      check is still TODO` and the same for step 2; `playbook check
      write-and-read` prints "can't run (2 problems)" and exits 1.

## Edit checks, run from the CLI

- [x] Edited by hand: a `[[param]] line` with `pattern = "[a-z ]{1,40}"`,
      step 1 `content = "{{param:line}}"` with `check = { output_contains
      = "frozen.txt" }`, step 2 `check = { exit = 0, output_contains =
      "live check" }`. `playbook check write-and-read`: "is ready to run".
      (First try used `{{param:line}}` inside `output_contains`: checks
      are matched as written, placeholders are not filled there. Now
      stated in `docs/PLAYBOOKS.md`.)
- [x] `playbook run write-and-read "line=playbook live check again"`:
      "Playbook write-and-read succeeded (2 steps)", each step "ok
      (passed, 1 attempt, 3 ms / 4 ms)", exit 0, in 0.02 s wall time (no
      model call); the file holds the new line. The overwrite needed no
      prompt (an operator run is its own approval).
- [x] `line=BAD!`: "can't run: param "line" doesn't match its pattern";
      no param: "can't run: missing param "line"". Exit 1, file unchanged.

## Break step 2

- [x] Step 2 changed to `cat notes/wrong.txt`, and a step 3 added (`touch
      notes/step3-ran.txt`, `check = { exit = 0 }`). Run: "Playbook
      write-and-read stopped: step 2 failed." Step 1 ok; step 2 "FAILED
      (exit 1, wanted 0, 1 attempt, 4 ms)"; step 3 not listed and
      `step3-ran.txt` not created; exit 1 ("failed at step 2"). Restored
      afterwards. (The shell's standard error is not in the report: shell
      checks and tails read standard output.)

## The agent runs one, with one approval

- [x] Daemon chat: "Use playbook.list to see my playbooks, then run the
      playbook write-and-read with the param line set to "agent run
      line"." The model called `playbook.list`, then `playbook.run`; one
      prompt: "Approval needed — playbook.run write-and-read", why: "Run
      playbook write-and-read (2 steps): 1. fs.write {…} check: output
      contains "frozen.txt" 2. shell.exec {…} check: exit 0, output
      contains "live check"". Answered `y` once; both steps ran with
      `confirmed: true` (the `fs.write` overwrite asked nothing more). Step
      2's check failed ("agent run line" has no "live check"), and the
      model reported exactly that from the report.
- [x] Same session, `line = "agent live check"`: one prompt, `y`, both
      steps passed, the model reported success. It also remarked on the
      untrusted-content wrapper around the report (expected: the report
      is fenced as untrusted).
- [x] Concern found: the terminal approval prompt shows the plan's line
      breaks as literal `\n` (the reason is neutralised as one line), so a
      long plan is hard to read in the terminal. Not fixed here.

## A schedule

- [x] Config: `[[schedule]] name = "attended-probe"`, `cron = "0 * * * *
      *"`, `playbook = "write-and-read"`, `params = { line = "scheduled
      live check" }` (the playbook says `unattended = false`). Daemon log:
      `cron "cfg-attended-probe" playbook "write-and-read": refused` and
      `didn't run playbook "write-and-read": Playbook write-and-read didn't
      run: it doesn't say `unattended = true`, so a schedule can't run it.`
      The file was not written.
- [x] Control: a `read-back` playbook with `unattended = true` (one
      `shell.exec cat`) on `cron = "30 * * * * *"`: `playbook "read-back":
      succeeded`.

## Audit

- [x] Daemon stopped, `audit export --event-type …`: 5
      `playbook_run_started`, 9 `playbook_step`, 5 `playbook_run_finished`
      (2 CLI runs, 2 agent runs, 1 schedule run; 2 + 2 + 2 + 2 + 1
      steps), 6 `playbook_run`: operator `succeeded`, `failed at step 2`,
      2 × `refused: couldn't start` (the bad and missing param), schedule
      `refused: not unattended` and `succeeded`. None of the four exports
      contains a param value ("agent live check", "scheduled live check",
      "broken run": 0 matches).

## Studio Playbooks page (operator, passed 2026-12-22)

- [x] Sidebar **Playbooks** lists each playbook with its description; a
      draft shows its `TODO` problems and no Run.
- [x] **Show file** shows the file as written; **Hide file** closes it.
- [x] The run form has one field per param; an empty field says "Fill in
      <param>"; **Run** shows "Running <name>…", then the report and a
      badge (Succeeded / Failed at step N).
- [x] Break a step: the report says which step failed; the badge is
      "Failed at step 2".
- [x] Close or reload the tab during a run with a slow step (`sleep 20`):
      the run stops before its next step (`cancelled at step N` in the
      audit), and the page, on reconnect, stops waiting and says so.
- [x] The topbar "?" on the Playbooks page opens the Playbooks guide page.
- [x] Chat and other pages keep working while a run is in progress.

## Not covered here

- [ ] A federation peer's `playbook.run` is refused (unit tests; needs two
      instances).
- [ ] A team specialist's `playbook.run` is refused ("playbooks can't run
      here") (by construction: specialists have no runner).
- [ ] An approval parked across a daemon restart is refused (unit tests).
