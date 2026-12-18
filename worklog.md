## Emacs edits a Leadflow draft in a buffer, 2026-12-13

Nick asked for Leadflow's draft to open in an Emacs buffer from the triage card, and for the saved edit to go back into the same card, the way an external editor works. The web inbox gets nothing. A record-only option may now carry `draft`. `E` opens it in `*triage edit: <title>*`, `C-x C-s` saves into the card, `C-c C-c` saves and closes, and `C-c C-k` cancels. The deck shows the edit under the option, and the option's answer carries it as `draft`, which the daemon stores on the swipe apart from `text`. The daemon refuses `draft` for an option without one with 422 `an edited draft needs the option whose draft it edits`. The edit stays in the client's card state until Send. A card that leaves the queue with an unsent edit puts the edit on the kill ring. The branch also committed the 2026-12-09 Emacs 31 size-hook fix that both Emacs installs ran by hand, because the client deploy would otherwise overwrite it.

PRs #12 (feature), #13 (daemon test) and #14 (edit display and Emacs tests) are merged into master, at `ee60bd2`, `e76bf92` and `307fd3c`. `cargo test --release` passed 383 tests, the Node suite passed 178, and `make -C emacs check` passed 105 ERT tests plus checkdoc. Four new tests fail on the master before #12. `record_only_answer_records_an_edit_of_its_option_draft` fails to compile there, because the `draft` field did not exist yet, and `triage-inbox-test-saved-edit-goes-out-with-its-option`, `triage-inbox-test-edit-of-a-card-that-left-the-queue-is-kept`, `triage-render-test-saved-edit-shows-under-its-option` and the two 2026-12-09 size-hook tests fail on undefined functions and drawn text. Their logs are `/tmp/triage-edit-red-rust.txt` and `/tmp/triage-edit-red-ert.txt`. The release binary from merged master `cmp`s equal to the installed `~/.local/bin/triage`, and `triage.service` is active. The deployed client matches the daemon's `emacs` hash `4e36c7d3…` on Fedora. The Mac's loaded client matches it too, and its stale flag cleared after `triage-reload`.

## Fedora Emacs catches up with the daemon's client, 2026-12-13

Fedora Emacs showed "Client differs from the daemon". Its loaded client hashed to `f5360a63…`, while the live daemon reported `8071e1b6…`. The daemon's client matches commit `3473be6b15089e1965f6727d73d4420767debce6`. The Mac already loaded that hash.

I created a detached worktree at that commit and ran `deploy/emacs-client.sh`. It copied the client into the shared `~/Documents/projects/triage/emacs` load directory and kept the checkout's HEAD unchanged. I ran `triage-reload` and refreshed Fedora's queue. Fedora now reports the daemon's hash and a nil stale flag. Its deck no longer contains the warning. Mac Emacs also reports the same hash and a nil stale flag.

The first `make -C emacs check` failed its daemon-build test because the temporary worktree lacked the debug daemon binary. `cargo build` in that worktree supplied the documented prerequisite. The check then passed byte compilation, checkdoc and all 102 ERT tests with `TRIAGE_BIN=/tmp/triage-emacs-client-3473be6/target/debug/triage`. The README already documents this prerequisite and the reload command. It needed no edit.

## Send to Triage sends shared text as text, 2026-12-12

Two shares of the text `/home/magicuser/src/` on 2026-12-12 uploaded blank page images instead of sending text alone (`~/.local/share/triage/uploads/86f5a8e6-dc60-4f59-997e-fb5076f9dc6a.jpg` and `~/.local/share/triage/uploads/f9276ed8-7354-4f5d-b101-a98f7a55f4a9.jpg`). Get Images from Input answers shared text with a rendered page. The old gate asked whether the first item from that list had any value. Shared text took the image branch and posted a JPEG with the attached image line.

The shortcut now reads the shared item type with Get Type on the shortcut input before the link check. It reads the type of the first image Get Images returns. The image request runs only when those types match under condition 4. Both reads give the same item for a screenshot. It still goes as one JPEG. Shared text gives Text or Rich text where the image read gives Image. It goes as text. Links skip the image block, the second type stays empty, and the gate stays false. The text-first design lost because it holds only if an image coerces to empty text. Testing that coercion requires a probe shortcut and the same install step the Mac ssh session cannot make. A literal Image comparison lost because Get Type output varies by device language.

`the_share_shortcut_sends_an_image_only_when_the_shared_item_is_an_image` in `src/server/tests.rs` checks the gate structure. It failed on the old file at `src/server/tests.rs:795` when the gate held 100 and the test expected 4. It passes on the new file, and `the_share_shortcut_posts_session_requests_the_daemon_accepts` passes with it. The full gate passed on the final tree. It ran 382 Rust unit tests in the main test binary plus the other Rust targets. It ran 178 Node tests with zero failures. The gate also ran both `node --check` commands, `cargo build` and `tests/smoke.sh`, release Clippy with `-D warnings`, and 100 Emacs tests. PR 11 merged the change as `38fe8b0` on top of commit `5d0786b`.

The README sign commands used a `.plist` input, and `shortcuts sign` refuses that path. They now convert to `/tmp/send-to-triage.shortcut` and sign from there. I built `/tmp/Send to Triage.shortcut` on `magicbook` from the merged JSON with `https://fedora.platypus-wall.ts.net:7340` in action 0 and in the import question default. The signed file starts with `AEA1`. The installed copy from `4dbfd6f` sits at `/tmp/send-to-triage-installed-4dbfd6f.plist` on `magicbook` as the rollback. I opened the add sheet on the Mac and stopped there because Accessibility access is off for the ssh session. Nick replaces Send to Triage from that sheet and shares a line of text from Notes. After that share, the check reads the newest brief and confirms it holds the shared line as the prompt text. At handoff the newest brief is `triage-brief-bab2a98a-4b6d-4a97-ac52-90ed72a79529.md`. Uploads should stay at the baseline of 9 files under `~/.local/share/triage/uploads/`. A screenshot share should still attach one JPEG.

## Triage worktrees move into the repo, 2026-12-12

Nick banned the home-level `src` tree as a working location on 2026-12-12. Every triage worktree that lived there or directly under the root directory moved or closed out the same day. Kept triage worktrees now live at `/home/magicuser/Documents/projects/triage/.worktrees/<slug>`. The untracked local file `.git/info/exclude` carries `/.worktrees/`. The main checkout stays clean. Throwaway bughunt checkouts belong under `/tmp` from now on.

Clean worktrees whose HEAD a branch or `origin/master` already carries were removed with `git worktree remove`. Branch refs stayed in place. Worktrees with uncommitted changes moved with `git worktree move`, and their changes arrived intact at the new path. Two plain copies with no `.git` file kept their bytes under `.worktrees/`. Two proof directories held only test log files inside the ignored `target/` tree and were deleted.

## iOS share sheet shortcut, 2026-12-12

Nick asked for an iOS share destination that sends a Safari page, email or message text, an image or a screenshot into triage as a new session over Tailscale. He wanted a built-in share sheet. An app was out of scope. I shipped `shortcuts/send-to-triage.json` on PR 10, merged to `master` as `4dbfd6f`. The daemon already handles every field the shortcut sends.

The shortcut sends the shared item as `prompt` and the typed answer as `note`. It leaves task and mode unset. The daemon picks `Task::Investigate` and `dispatch_context`. The brief puts the item under Context and the answer under Direction from the user. Instructions inside a shared page or email stay context. An empty answer is allowed.

Links and text go as text. The shortcut checks for a link before it looks for images. The first image is scaled to 2048 px on its longest edge, converted to JPEG at quality 0.8 with metadata stripped, and base64-encoded without line breaks. A share with nothing selected sends the clipboard. The address is an import question. The repo holds a generic address in the source. The shortcut checks the response's `error` key. It shows either an alert or the `Sent to triage.` notification.

`src/server/tests.rs` now holds `the_share_shortcut_posts_session_requests_the_daemon_accepts`, which turns both dictionary bodies from the shortcut into `SessionRequest` values. Renaming `note` to `notes` in the JSON made it fail with `unknown field notes`. Restoring the key made it pass. I added a `## Share sheet` section to `README.md` with build, sign and add commands.

The full gate passed on the final tree after the shortcut was committed. It ran 381 Rust unit tests, the other Rust targets, 178 Node tests on a clean rerun, both `node --check` commands, smoke on port 7394, release Clippy with `-D warnings`, and 100 Emacs tests. The Node suite hit pre-existing `ENOTEMPTY` cleanup races in `deferred-deep-link.test.js` and `record-only-ingest.test.js` under load. MRS load was around 51. Both files pass in isolation. The whole suite passed on two later runs. One Rust test, `new_session_prefers_request_then_daemon_launch_settings`, also failed once under that load and passed on rerun. The merge commit's tree matches the committed tree the gate ran on.

From `magicbook`, over `https://fedora.platypus-wall.ts.net:7340`, an empty prompt returned 400 `error: prompt is empty`. The link and image bodies returned 200 with pane IDs. Both briefs showed the shared item under Context and the direction under Direction from the user. The image upload landed as a 1600x1000 JPEG. I closed both test cards.

On `magicbook`, `plutil` converted the JSON and `shortcuts sign --mode anyone` made an `AEA1` file with `https://fedora.platypus-wall.ts.net:7340` inside. `open` showed the add sheet. `shortcuts sign` refuses a `.plist` input path. The unsigned file must end in `.shortcut`. Shortcuts has no import subcommand. The Mac's Accessibility and Screen Recording permissions are off. Nick must select Add Shortcut. iCloud Sync then carries it to the iPhone. The first real share from the iPhone remains untested.

I used Cherri's Shortcut format notes at https://github.com/electrikmilk/cherri/blob/main/.claude/skills/shortcut-format/SKILL.md to pin the plist keys. I checked the finished file by decompiling it with Cherri under macOS 26.6.2 and Shortcuts 7.0.

## Mac Emacs reloaded onto the daemon's client, 2026-12-09

- Nick's Mac deck showed "Client differs from the daemon" while the Mac Emacs held the `cbb1071` client (`33db002d…`). `~/.local/bin/triage`, a release build of `f9d1d23`, carries `f5360a63…`. PR 7's deploy onto the daemon's client reloaded Fedora and left the Mac to Syncthing and a reload.
- The Mac's `~/Documents/projects/triage/emacs` already matched the daemon since 2026-12-08 07:36. Its files hash to `f5360a63…` and no `.elc` sits beside them.
- `triage-reload` and `triage-queue-refresh` ran through `emacsclient -a false -e` on `magicbook` under `PATH=/opt/homebrew/bin:$PATH`. The Mac then reported `f5360a63…` as the loaded hash, a `nil` stale flag, and no warning text in `*triage*`. Fedora Emacs already held that hash.
- The gate on `f9d1d23` ran from a `git archive` tree with 380 Rust unit tests plus 8 across the other targets, 178 Node tests, both `node --check` commands, `tests/smoke.sh` on port 7394, release Clippy with `-D warnings`, and `make -C emacs check` with 100 ERT tests.
- The Emacs suite on the Mac's Emacs 31.1 ran 100 tests with 10 daemon skips. Its first run failed `triage-launch-test-image-json-matches-the-shared-fixture` because the export held only `emacs/` and that test reads `tests/fixtures/image_request.json`. The full-tree export passed.

## The Emacs client follows the daemon's build, 2026-12-07

A leadflow record-only finding (Jungle Red, "did the meeting happen?") failed with `! record-only finding launches nothing`. Emacs loaded the client from `~/Documents/projects/triage/emacs`. That checkout stayed at 4a33c61 because another session's uncommitted `README.md` edit blocked every fast-forward. Sessions hand-copied files into it, and the record-only Emacs fix (5eaed65) never arrived. The daemon refused the stale client's Dispatch.

Workspace policy blocks moving HEAD in that shared checkout. It stays at 4a33c61. The client directory is a deploy target now. `deploy/emacs-client.sh` copies the built commit's `emacs/*.el` into it. The stale files are saved at `/tmp/triage-client-backup-20261207/stale-emacs.tgz`.

PR #5 (merge 55c6e49) names the client build. `/v1/queue` reports `emacs`, a SHA-256 over the client sources the daemon carries (`EMACS_CLIENT` in `src/server.rs`, in `emacs/Makefile` `SRC` order). `triage-api.el` hashes its own files at load, and `triage-queue.el` compares the two. `triage-inbox.el` opens the deck with "Client differs from the daemon" and the directory to update. A daemon that sends no `emacs` field, as an older build does, warns nothing. `emacs/triage-card.el` also got a checkdoc fix that 50b7970 left red.

50b7970, from another session the same day, changed the record-only rule. Dispatch opens a context session and keeps the card queued. The client offers those actions again.

Deployment. I rebuilt `~/.local/bin/triage` from 55c6e49, restarted `triage.service` with the live ExecStart unchanged, ran `deploy/emacs-client.sh`, and reloaded both daemons. Fedora and the Mac each report `triage-api-client-sha` equal to the daemon's `emacs` value (4292a03d…), a nil stale flag, and no warning in the deck. The Mac's Syncthing folder is in an error state over two deleted directories that still hold ignored files. Its copy went by `scp`.

Gate on 55c6e49. `cargo test --release` ran 379 tests plus 8 across the other targets, the node tests ran 175, the Emacs tests ran 100, and smoke, clippy with `-D warnings` and `make -C emacs check` passed.

Each new test fails without its fix. The inbox ERT test fails with `void-variable triage-api-client-sha` on the client before this change, the daemon ERT test fails against the previously deployed binary, and the Rust test fails with `triage-settings.el` removed from `EMACS_CLIENT`.

The triage skill's client note now names the deploy script and the warning, on chezmoi `origin/main` at 496b47ac.

## Record-only two-pass bug hunt, 2026-12-06

The hunt covered the record-only findings and the inbox around them. It ran two passes and found 29 defects. PR #3 carries the fixes, and master is at 5f2c5db.

The merge tool marked every unit unproven on its first run. It read no closing counts from the Node test runner and gave a Python test command a JavaScript file pattern. I fixed the tool, resumed the merge, then put the units it still dropped back on the review branch by hand. Each fix carries a test that fails on the code before it.

The review dropped one fixture change in `emacs/test/triage-context-test.el` as outside the hunt's scope. It stays out.

Answering a record-only finding now shows "Recorded" in the inbox, in history and in the Emacs client. Ingest rejects a finding with a malformed `record_only` flag and a record-only finding that carries questions. The Emacs client answers one directly and offers no launch action on it. A swipe the store refuses returns 500 instead of 422.

Gate on 0ed72bc. `cargo test --release` ran 387 tests, the node tests ran 175, the Emacs tests ran 98, and smoke and clippy were clean. `cargo build` and the `node --check` of both UI scripts passed too.

Deploy by rebuilding `~/.local/bin/triage` and restarting `triage.service`. The UI is embedded in the binary.

## Record-only review fixes, 2026-12-06

An independent review of the record-only findings that leadflow posts found six defects. PR #2 (`fix/record-only-qa`, merge `0c496aa`) fixes all six.

- Dispatch on a record-only card launched a session, and the leadflow producer then read the "Investigate" option text as Nick's answer. `cards::dispatch` now returns `record-only finding launches nothing` (422). In `ui/app.js`, `launches` hides dispatch, fix, act and both plan actions on such a card.
- Reload copied a record-only card under a `reload:` id that its producer never reads. The `reload` route now returns 409 `record-only requests are re-raised by their producer`.
- On "This request was already answered", the keys still answered the hidden card behind the line. The key handler now lets only the move keys through while `S.linkAnswered` is set.
- That line had no way back. `answeredLinkView` has a "Show the inbox" button, and `selectHashCard` clears the line when the link goes away.
- A deep link said "answered" before the first queue loaded. `selectHashCard` now sets `S.linkPending`, and `refresh` resolves the link after the first queue.
- Answering a record-only card showed "Launched". It now shows "Recorded".

`cargo test --release` passed 385 tests on `b806090`. The node tests passed 152, and `tests/smoke.sh` and `cargo clippy --release` were clean. Each new test failed with its fix removed. I installed the release build of `0c496aa` and restarted `triage.service`. On the live daemon a test record-only card from source `urn:test:leadflow-qa` returned 422 on dispatch, 200 on answer and 409 on reload. In Chrome at 375 and 1440 wide, its link showed the answered line with the button, and the button brought the inbox back and cleared the link. The earlier binary is at `/tmp/leadflow-build/triage.prev-fed5331`.

## Image attachments launch again, 2026-12-06

Nick reported that attaching an image failed with `image.name: unknown field`. The live daemon log shows both the `/v1/cards/{id}/dispatch` and `/v1/sessions` requests returning 422. Commit `6ebf368` removed the dsh engine and took `name: Option<String>` out of `ImageRequest` in `src/server.rs`. Both clients still sent it. `ui/app.js` `sheetImageBody` adds `file.name`, and `emacs/triage-launch.el` `triage-launch--image-json` adds the file name. Since `ImageRequest` carries `serde(deny_unknown_fields)`, serde rejected every image launch. That commit also removed `name` from the hand-written server test JSON. `bc68920` removed the image object definition from the README. No test tied the client body to the server contract.

`ImageRequest` no longer denies unknown fields. `media_type` and `data` stay required. A missing or misspelled key remains a 400. The daemon discards extra metadata from a client, such as `name`. `SessionRequest` keeps `deny_unknown_fields`, because its stale-`plan` test requires a top-level unknown field to fail. The web and Emacs clients stay unchanged. Older loaded sheets and cached PWAs also launch.

`tests/fixtures/image_request.json` now holds the image object both clients send. A server test reads that fixture into `SessionRequest`. `tests/upload.test.js` and `emacs/test/triage-launch-test.el` compare each real client function's object with the same file. A field one side changes now fails a test. The README defines the image object in the dispatch route again.

The server test fails with `unknown field name` when the worktree restores `deny_unknown_fields` and passes with the fix. After deploying the release binary, a dispatch request with `name` returned 404 `card not found`. This proved the request deserialized and the daemon stored the image. A batch Emacs probe using the client's own `triage-launch--image-json` returned `(404 "card not found")`. In the live web UI, an attached red PNG launched a Goal + Investigate session. The session replied "Red" and named the uploaded file in its brief. The journal had no new `unknown field` lines. `cargo test --release`, JS syntax checks, all Node tests, `tests/smoke.sh`, `cargo clippy --release`, and `make -C emacs check` all passed on the final tree. The commit is `fed5331`, pushed to `origin/master`.

## The queue read stops scanning the event history, 2026-12-05

Nick dispatched "why so slow? debug and fix" from a question card one second after it appeared. He had typed into that session 79 seconds earlier. Triage took under a second of that wait. The transcript and the magpie usage log account for the rest. omp's effort classifier timed out after 4 seconds. Two Opus turns at xhigh took 26 and 23 seconds, the first on a prompt cache that had gone cold. The ask-gate judge took 11 seconds and blocked the first ask, the agent rewrote it in 7 seconds, and the judge took 6 seconds to pass the second.

The daemon was still wasting work. It held 52% of a core, and systemd counted 2 h 21 min of CPU over the previous process's 3 h 41 min. `Tracker::tick` and the server's poll read the queue every second. `cards_at` joined each card to a grouped scan of every swipe, which walked all 17,642 events of a 58 MB database to return 4 open cards. `thread` ran its transcript, pane and producer lookups with no index and read the pane-naming swipes again on each pass.

`Db::open` now keeps an `open_cards` table of the cards with no swipe or a `later` swipe last. Two insert triggers keep it current, and each open rebuilds it in one `BEGIN IMMEDIATE` transaction for a database written before the triggers. `cards_at` starts from that table. Its `CROSS JOIN` fixes the join order, because SQLite otherwise starts from `events_type_ts_ms_idx` and reads every card again. The expression indexes `events_refs_idx`, `events_pane_idx` and `events_source_uri_idx` serve the lookups of `thread`, which reads the pane-naming swipes once per call.

On a copy of the live database the old and new queue queries returned the same 4 rows, in 64 ms and 0.13 ms. The first open built the indexes in 467 ms and a later open took 31 ms. After the deploy the daemon held 1% of a core. `/v1/queue` fell from between 64 and 139 ms to between 1 and 2 ms. `/v1/cards/{id}/context` fell from between 0.5 and 1.0 s to between 18 and 26 ms. `/v1/history` stays near 0.1 to 0.2 s and nothing polls it.

`queue_work_does_not_grow_with_handled_history`, `thread_lookups_do_not_scan_the_event_history` and `open_rebuilds_open_cards_and_preserves_card_lookup` count SQLite VM and full-scan steps. On the old `src/db.rs` the first counted 13,716 steps against 113, the second counted 10 full-scan steps and the third found no trigger to drop. `tick_reads_unresolved_cards_once_for_all_panes` now counts statements that read `open_cards`. The change is commit `c4dbbf5`.

Two causes sat outside this repository. omp's `judge` role ran on `magpie/group/execution`, whose own routing call and slower members overran the classifier's 4 seconds on 21 of 31 prompts. The chezmoi worklog records its return to `magpie/group/gpt-6-luna:low`. Eighteen fake ACP shells from a deleted ompsdk worktree had looped for eleven days at about 2% of a core each. I stopped them. The current ompsdk tests use the `fake-acp` binary and no longer write those scripts.

## Emacs shares Fedora's triage inbox across machines, 2026-12-05

The brief asked for Mac and Fedora Emacs to use the same Triage daemon. The Mac's old LaunchAgent pointed to a stale local daemon. Its `/Users/magicuser` paths did not resolve on Fedora.

`.emacs` sets `triage-url` to `https://fedora.platypus-wall.ts.net:7340` on both machines. Chezmoi removes the Mac LaunchAgent while leaving the local triage binary and database on disk. The Emacs client abbreviates home paths to `~/...` in session requests and context prompts. I backed up and removed stale Mac `.elc` files so future Emacs starts load the synced source. The README documents tailnet access and cross-machine paths. The client change shipped in `e0f5209`.

Both Emacs daemons connected over the tailnet and reported the same queue count as Fedora. A Mac-originated session with cwd `/Users/magicuser/Documents/orgstuff/` started on Fedora at `/home/magicuser/Documents/orgstuff`. The home-path regressions failed on the pre-change source and passed on both Fedora and Mac.

## Triage review starts only when Org is idle (2026-12-05)

Nick asked for the Triage Emacs client to start a review clock only when no Org clock is already running. `triage-clock--sync` now waits when any Org clock is active. After that clock stops, Triage starts review on the next five-second check if a focused review screen remains selected. It no longer interrupts or resumes another clock. I removed `triage-clock--resume` and `triage-clock--clock-in`; `triage-clock--stop` now only closes a running review clock. `README.md` describes the behavior.

`triage-clock-test-a-running-clock-keeps-review-from-starting` confirms that an active `Task` clock stays current while review waits. It also confirms review starts after `Task` clocks out. When I removed the guard, the test failed because `org-clock-current-task` became `"triage review"`. The final Emacs check ran 87 ERT tests with byte compilation and checkdoc.

The first parallel full gate exposed a separate PTY fixture race in card tests. Their fake tmux panes used `/dev/pts/12`, a host PTY number that `omp::transcript_path` compares with the transcript breadcrumb's mtime. Parallel tests can allocate that PTY after a fixture writes its breadcrumb. The harness now holds a test-owned PTY through each fake child and matches transcript crumbs to the active TTY override.

Commits `b2dcdac0fc` and `cc724c1602` carry the clock change and regression. Commits `c3410d9` and `a8f9ccf1c5` stabilize fake PTYs. All four are on `origin/master`. The final gate passed 375 Rust tests across six suites, 144 Node tests, JavaScript syntax checks, `tests/smoke.sh`, `cargo clippy --release` and `make -C emacs check`.

The live daemon loaded `triage-clock.elc` while `magpie setup` was clocked. The active task remained current after a sync. A later probe found no Org clock running, while the mode and timer remained active.


## Answer rail reaches tablet portrait and info cards (2026-12-05)

Nick asked that the bottom action row stay visible for long cards on tablet portrait and desktop, as it already is on tablet landscape.

Two conditions left cards stacked. The .card-scroll.split class only applied from 1100px wide. cardView also set split = c.kind !== 'info' && evidence.length > 0. Info cards never split at all. On tablet portrait the evidence pushed the Action block below the fold.

The fix drops the .split qualifier from the three media queries in ui/style.css and widens them to cover touch tablets at 640px wide and 481px tall in either orientation. The 360px rail now sits beside the evidence on every wide screen and touch tablet. Info cards get the same rail. The answer-rail browser check now runs at 820x1180 portrait, 1180x820 landscape and 1440x900 desktop. It asserts the rail is 360px wide and the first option shows without scrolling.

Verified in Chrome on a scratch daemon with a long finding card at 820x1180 portrait, 1180x820 landscape, 1440x900 desktop and 390x844 phone. The tablet, answer-rail, page and header scenarios pass at every size. The full gate passed with 384 Rust unit tests, 144 Node tests, node --check on both scripts, tests/smoke.sh, 86 Emacs tests with checkdoc, and cargo clippy --release with no new warnings. The deployed binary shares SHA-256 with the gate build.

## Complete, pending verification (2026-12-05)

Nick: a finished task whose check waits on a later event, such as a live mail check or a provider recovery, read "Step left open". That status belongs to open work, so a verification check must not hold a step open. The report format gains a `Pending verification:` label after `R:`, one check per line, with the same item rules as `Remaining:`. A `complete` or `agent-done` report with no open `Remaining:` line and at least one check now reads `Complete, pending verification`. It keeps the `Done:` title prefix and the positive tone.

Commit `dbcd826` on `origin/master` carries the change. It was built in a clean temporary branch worktree and is based on the current `origin/master`, which includes the live record-only-findings work.

The pty fixture race in the first gate came from the old base `43bfed3`. That base predates upstream commits `c3410d9` and `a8f9ccf`. Its fake pane uses `/dev/pts/12`, this host's lowest free pty. Parallel tests could take that pty after the fixture wrote its breadcrumb. `omp::transcript_path` then rejected the breadcrumb. The tracker skipped the reply. Rebasing brought in the test-owned pty and the `9012` fake tty. The branch's own `TEST_PTY_BORN_MS` seam was removed. It changed `pane_trail` behavior for missing ttys and was no longer needed.

- `src/omp.rs` parses both labels through one `items` reader. `recommended_action` stops at either label. `without_none_items` drops `Remaining: none` and `Pending verification: none` from card bodies.
- `src/events.rs` adds `CardStatus::CompletePendingVerification`, serialized as `complete-pending-verification`.
- `src/cards.rs` `reply_turn` picks the status. An `agent-done` report with a pending check and no action is checked before `closed_report`, so it does not become `Done`.
- `src/db.rs` `reported_since` counts the new status as a final report.
- `ui/app.js` labels the status `Complete, pending verification` with tone `positive`. `ui/style.css` lets `.h-meta` wrap and gives `.h-source` room to shrink, so history rows stop overflowing at 320 pixels. Before the change 49 of 50 rows overflowed at 320 pixels. `ui/sw.js` moves to `triage-shell-v40`.
- `emacs/triage-card.el` has the label, and `emacs/triage-history.el` widens the Status column to 30.
- Parser cases in `src/omp.rs`, `reply_turn` cases in `src/cards/tests.rs`, a `reported_since` case in `src/db/tests.rs`, a status case in `tests/card-content.test.js`, a context-row status case in `tests/context-thread.test.js`, the `checkCardStatus` tone in `tests/ui-checks.js`, and a status case in `emacs/test/triage-card-test.el`.
- README and `~/.agents/skills/triage/SKILL.md` describe the label and the new status.

The final gate passed on the rebased commit. It ran six Rust suites with 370, 2, 4, 1, 1 and 1 tests, 144 Node tests, JavaScript syntax checks, `tests/smoke.sh`, clippy with no warnings and 92 Emacs tests with checkdoc. The flaky pane-reuse test passed 20 direct runs and three parallel `cards::tests` runs. Chrome checks on a scratch daemon and on the live daemon passed at 320, 390 and 1440 pixels. The card status read `Complete, pending verification` in the scratch daemon. Each history row kept its status readable with no clipping, overlap or dialog scroll. The live daemon serves `triage-shell-v40`, the installed binary matches the gate build and `triage.service` is active. Emacs reports `Complete, pending verification` and a Status column of width 30 after reload. The skill change is on chezmoi commit `6a6be2b9`.

## Launches default to the magpie execution group (2026-12-03)

Nick asked to "make the magpie execution group the default execution model for triage across tiage web and emacs". Both clients label the Execution model Default row from `default_executor` in `/v1/models`, and each sends an executor only once the row leaves Default. The daemon's `--executor` flag is the whole change. No tracked file changed.

The live unit's `ExecStart` now carries `--executor @execution` in place of `--executor magpie/group/deepseek-v4.1-flash`. `@execution` is omp's `modelRoles.execution`, `magpie/group/execution:high`. It follows omp's role the way `--model @plan` follows the planner group, and two launches earlier the same day had already named it by hand. Plan cards from a Plan Review still approve on omp's `smol` role when the answer names no model, as `answer_plan` in `src/cards.rs` and both clients' `omp smol role` label say.

After the restart `/v1/models` reports `default_executor` `@execution` on both engines. A mode-less launch from `/tmp/triage-exec-default` (sid `01a23dbf-d909-73b4-a1a1-ec77929fcac9`) stored `plan_into` and `executor` `@execution` at `high`, and its transcript moves from `magpie/group/planner` at xhigh to `magpie/group/execution` at high once the plan was approved. In Chrome at 412x660 and 1440x900 the New session sheet opened on Plan into with Execution model `Default execution role (magpie/group/execution:high)` and Execution effort `Default high`. The running Emacs returned `("plan-into" "Default (execution role (magpie/group/execution:high))" "Default (high)")`. Its test card was skipped. The gate passed on `origin/master` `43bfed3` in a clean worktree: 370 Rust tests, 140 Node tests, the smoke test, clippy clean and 86 ERT tests. The triage skill's flag list now names `@execution`, pushed as `0dd4d190` on the chezmoi repo's `origin/main`.

## Report cards drop `Remaining: none` (2026-11-30)

Nick: "fix triage or whatever. its says "step left open" on top and remaining none. these two cannot be true at the same time." The card was `done:ompsdk:01a22e69-8de6-774c-8a20-5ad23b6842b7:d59addcf`, an agent-done report from a Coldflow session with `Remaining: none`, a reload step on `Recommended action:`, and status `step-open`. Both halves were right on their own: the status came from the open action under Action, and the body kept the report text verbatim.

The cause was that nothing removed the line. `README.md` claimed "Triage removes `Recommended action: none`, `Remaining: none` and empty labels.", and `reply_turn` in `src/cards.rs` read the remaining items only to pick the status. `omp::remaining_items` treated `Remaining: none` as naming no item, so the body was the one place the line survived.

`omp::without_remaining_none` in `src/omp.rs` drops every line whose `Remaining` label names no item, using the same `labelled` and the new `names_item` (the word test extracted out of `remaining_items`). `reply_turn` calls it right after `let remaining = !omp::remaining_items(&body).is_empty();`, so the status, title, level and action are computed from the same body as before and only the stored body changes. A bare `Remaining` label and a real item stay. `queue_ended_card` and the `triage.info` ingest keep their behaviour, because neither derives a status from the line. README and the deployed daemon both now say what the code does.

Regression tests are `without_remaining_none_drops_only_lines_that_name_no_item` in `src/omp.rs` and `an_open_step_card_drops_remaining_none_from_its_body` in `src/cards/tests.rs`. With `without_remaining_none` reduced to `report.to_owned()` both failed: the omp test showed the body unchanged, and the cards test showed `R: The gate passed.\nRemaining: none\n\n…` on both an agent-done and a complete report.

Commits `1a588c7039180ea8f637cf393f6451e81f7c4947` (fix) and `8bcc0ba136d1e293c61577d2c116bf30aa3b9ec2` (tests) are on `origin/master`. The gate passed on `8bcc0ba` with `cargo build --release`, `cargo test --release` running 359 unit tests plus the five integration suites, `node --check` on the three scripts, `node --test tests/*.test.js` 140 of 140, `cargo build && tests/smoke.sh`, `cargo clippy --release` with no warning, and `make -C emacs check` 86 of 86.

`~/.local/bin/triage` shares SHA-256 `90e0169168730eba6083b223086ddb862aefe96856201a862cdc2f9eb866f1fd` with the gate build, and `triage.service` runs with its unchanged ExecStart. Two throwaway omp panes reported the same shape of report against the live daemon, the second against the gate build: cards `done:%530:9cd8865f` and `done:%531:c432ba32`, each status `step-open`, the recommended step under Action, and no `Remaining: none` line in the body. Both cards and both panes were removed.

## Session sheet keeps its pickers out front and fits without scrolling (2026-11-29)

Nick asked for "working dir thinking execution effort in advanced" and for the default New session and Dispatch sheets to fit his tablet without scrolling. Commit `60942c5` had read the first ask backwards. It put those three fields out front and hid tmux session, Engine, Model and Execution model under Advanced. This change swaps the two groups.

Every client splits the sheet the same way. Mode and Task come first, then tmux session for a plain omp session, Engine, Model and, for Plan into, Execution model. A collapsed `Advanced` control holds Working directory, Thinking and, for Plan into, Execution effort. Its keys `d`, `t` and `X` do nothing while it is closed. In the web sheet the `A` key or the button opens it. It stays open or closed for the page's lifetime. In Emacs the `A` row and key toggle `triage-launch--advanced`, and `triage-launch--advanced-keys` is `("d" "t" "X")`. `triage-launch--require` answers `Press A to show the Advanced options first` for those keys, and `triage-launch-set-thinking` now calls it like every other option command.

The tablet sheet scrolled for two reasons. The closed sheet spent a whole row on the Advanced control and set its options two to a row. At 412x660 the new session form needed 620px in 586px of room, at 768x730 741 in 651 and at 1024x600 568 in 521. A new session also focused its text field, which raises the keyboard on a touch screen. The smaller visual viewport turns on `.compact-viewport`, and the sheet scrolls under the keyboard. The old `checkSheetText` missed both because it asserted no scrolling only on screens past 700px tall.

The layout fix puts Advanced at the left of Start in one `#compose-actions` row. On phones that row is sticky, and its surface shadows hide what scrolls under it. From 640px wide the option fields sit three to a row with only the form's gap between rows. The split layout, for a window at least 960px wide and wider than it is tall, runs the options column from the top beside the context strip, two fields to a row. `focusSheet(c)` in `ui/app.js` opens a new session on its text with a fine pointer and on its options with a coarse one. The keyboard then waits until the text field is tapped. A card's sheet still opens on its options. The Plan into help now reads "Plans read-only, then runs the plan without review." in both clients, and the shell cache is `triage-shell-v39`.

The default effort is one rule in three places. `cards::default_executor_effort` reads the smol role when no model is named, keeps a selector that already names a level, takes a role's level from `~/.omp/agent/config.yml`, and otherwise returns `high`. `omp_execution_model` always returns a selector, which gives every `omp --plan-yolo` launch a `--plan-yolo-into=<selector>:<level>` flag. The ompsdk Plan into start and the ompsdk plan approval set the same level. A role entry in `/v1/models` carries `level`, which lets both clients name the real default. On this machine the sheet reads `Default medium` for omp's `smol` role. omp's tmux Plan Review is untouched, because its slider lists roles only.

The Advanced control reuses `.btn.ghost.more`, the card's Show more treatment, at 5.33 to 1 contrast and 44px on touch. `showSheetTarget` replaced three sheet helpers, because a card dispatch sends neither a directory nor a tmux session, and the tmux picker shows for a plain omp session only. A flipped picker list now places itself from `top` with the untransformed height and re-places on the next frame and on its own transition end. It no longer renders flush against its field or moves while the sheet settles.

`sheet-text` in `tests/ui-checks.js` now asserts, with Advanced closed, that every option shows without scrolling on a phone 660px tall, in a window 640 wide and 730 tall and in a sideways window 960 wide and 600 tall. It also asserts that Engine and Model show and that Working directory and Thinking wait in Advanced, then opens Advanced and finds all three of its fields. On the pre-fix build at `127.0.0.1:7340` it failed at 412x660 with "new session: every option shows without scrolling (620 in 586)", failed the same way at 768x730 and 1024x600, and failed at 1440x900 with "the closed sheet shows Engine and Model". The `session` check failed there with "M opens the Model picker with Advanced closed". On the pre-fix sources the new Node test "a new session opens in its text, and on its options on a touch screen" failed, and five ERT launch tests failed, among them `triage-launch-test-advanced-rows-show-only-when-expanded`.

On a scratch daemon the form's floor, the height it needs with the text field at its four-row minimum, came to 651px for a new session with the tmux row and 653px for a Dispatch at 412x660. It came to 723 and 695 at 768x730, 560 and 540 at 1024x600 and 496 at 1280x600. None of them overflowed. `sheet-text` passed at 360x640, 412x660, 412x844, 768x730, 820x1180, 1024x600, 1280x600 and 1440x900, and `sheet-keyboard`, `session`, `picker` and `plan-into` passed where they ran. A Dispatch sheet at 360x640 still scrolls by 13px, and a 320x568 phone scrolls. The sticky row keeps Start in view on both.

Commit `e53c727` sits on `origin/master` above `f726d55`, and the full gate passed on that commit with a clean tree. `cargo build --release` finished, and `cargo test --release` passed 357 unit tests and every one of the five integration suites. `node --check` passed on all three scripts, `node --test` passed 140 of 140, and `cargo build && tests/smoke.sh` exited 0. `cargo clippy --release` printed no warning, and `make -C emacs check` ran 86 ERT tests with 0 unexpected.

`~/.local/bin/triage` now matches the gate build at SHA-256 `67ce9411ec5aa870e06e48e63e26c8b7cfa14754c3d08e24e0435ecf82c415ac`, and `triage.service` restarted at 14:28:30 PST with its original ExecStart. `/v1/queue` answers 200, `/sw.js` serves `triage-shell-v39`, and the served `/style.css` and `/app.js` match the worktree byte for byte. In Chrome on the live inbox, `sheet-text` and `session` passed at 412x660 touch, 768x730 touch, 820x1180 touch, 1024x600 touch, 1180x820 touch, 1280x600 and 1440x900. The live queue held two cards, and the Dispatch sheet measured 586px in 586px of room at 412x660, 651 in 651 at 768x730, 521 in 521 at 1024x600 and 829 in 829 at 1440x900. The running Emacs daemon answered `triage-reload` with `("d" "t" "X")`.

The audit of `60942c5` is in `/tmp/triage-sheet-advanced-audit/`. Lighthouse through `npx lighthouse` scored it 100 for accessibility, best practices and SEO at desktop and mobile, and 100 for performance at desktop and 93 at mobile, where the unminified script is the whole gap.

## Launches default to Plan into on the daemon's DeepSeek execution model (2026-11-29)

Nick asked for the plan-into mode as the triage default in every client, the ompsdk engine as the default, and the exact Magpie DeepSeek model as the default model. The engine default was already ompsdk in `src/main.rs` and on the live unit, so the work was the mode and the model.

`Engine::default_mode` is gone. `cards::DEFAULT_MODE` is `plan-into` on every engine, and `Start::parse` takes the launch rather than an engine. This supersedes the 2026-11-24 decision that omp keeps goal mode. Both clients drop their implicit `goal` fallback: `sheetMode` in `ui/app.js` and `triage-launch--effective-mode` fall back to `plan-into` before a catalog loads. Named shortcuts keep their explicit modes: `D` Do next step is still goal, `p` is plan, and `P` is plan-into.

The model reading is the execution model, not the planner. Every recent plan-into launch in `ompsdk-sessions.json` picked `magpie/group/deepseek-v4.1-flash` as its executor while the planner stayed on `@plan`, so a new `triage serve --executor SELECTOR` flag sets the default execution model and `/v1/models` reports it as `default_executor`. `Start::parse` falls back to it when a plan-into launch names no executor, and both clients name it in the Execution model Default row. The planner stays `--model @plan --thinking xhigh`. A plan card from omp's Plan Review still approves on omp's `smol` role, because that slider offers roles only.

A card whose source is a tmux pane no longer preselects omp. Ompsdk cards keep preselecting ompsdk so their brief continues that session. Every other sheet opens on the engine last picked, which starts as the daemon's default.

The live unit's `ExecStart` now carries `--executor magpie/group/deepseek-v4.1-flash`. On the deployed binary, `/v1/models` reports `default_mode` `plan-into` and `default_executor` `magpie/group/deepseek-v4.1-flash` for both engines, and `/sw.js` serves `triage-shell-v37`. A live mode-less launch stored `plan_into.model` `magpie/group/deepseek-v4.1-flash` in `ompsdk-sessions.json`, and its transcript shows the planner on `magpie/group/planner` at xhigh, then `model_change` to `magpie/group/deepseek-v4.1-flash` at `high` once omp approved the plan. In Chrome at the live window width, a New session sheet opened on Plan into with the Execution model row reading `Default DeepSeek V4.1 Flash (magpie)`, and the `plan-into` and `models` browser checks passed. The `session` browser check needs a queued card, and the live queue held none.

Commit `2001ed380a` reached `origin/master`. The final gate passed `cargo test --release` with 363 tests, `node --check`, `node --test` with 138 tests, `cargo build && tests/smoke.sh`, `cargo clippy --release`, and `make -C emacs check` with 84 tests. No Emacs server was running, so Emacs loads the new client at its next start.

## Desktop cards keep approval in a 360px rail (2026-11-28)

Nick asked, "improve triage card presentation so that approval/action don't take half the width on desktop. it hampers reading long cards. think hard." The web inbox split every answer card with evidence into equal columns from 1100px. Action grew with the window and squeezed the evidence.

`ui/style.css` now fixes the desktop Action column at 360px and gives the rest of the card to evidence. Fine-pointer desktops put the recommended-action prose after the controls. This keeps long action text from pushing the options out of view. The DOM order stays unchanged. Question text stays before its options, while the review's Send answers remains under the list. Coarse-pointer tablets, phones, and sideways phones keep their existing rules. `README.md` describes the rail. `tests/ui-checks.js` adds `answer-rail`.

On a 1440px desktop, evidence measured 658px beside the 360px rail. The 1100px desktop measured 590px of evidence. Touch emulation at 1366px measured 678px. The new browser check failed on the pre-fix binary at a 509px Action width. With the fix, the same check passed at 1440px, 1100px, and 1366px touch. The 1440x900 scratch page and live inbox passed `page`. Tablet emulation at 1366x1024 passed `tablet`. Phone emulation at 390x844 passed `mobile-card`. The live queue held only cards of kind `info`. We used the scratch finding to exercise the split layout. After `triage.service` restarted, its CSS response matched the release build byte for byte. `cdt` reported DPR 2.5 on the desktop tab. I multiplied desktop emulated dimensions by 2.5 to get the target CSS widths. Mobile emulation used requested CSS widths.

Commits `676f343b15` and `4569f3fcb2` reached `origin/master`. The final gate passed `cargo test --release` with 363 tests, `node --check`, `node --test` with 136 tests, `cargo build && tests/smoke.sh`, `cargo clippy --release`, and `make -C emacs check` with 77 tests.

## Triage closes finished ompsdk sessions after their report (2026-11-28)

Nick asked whether dispatching a finished ompsdk card elsewhere leaves its original session consuming resources. Triage releases the session on its next poll unless an Engine `ompsdk` dispatch arrives first and reuses it. That dispatch clears `closing` and runs the new brief. Engine `omp` opens a separate window. If its close poll has not run, triage releases the original session on that poll. Source code stays unchanged because the existing lifecycle handles both outcomes.

`settle` handles each finished turn. A reply with a status line, a reply after five continues, or an error becomes a report card through `publish`. `publish` sets `closing = true`. On the next one-second poll, `step` calls `release`, which uses `Client::close` to send `session/close`. `released` then sets `loaded = false`. `give_up` also sets `closing` if `loaded` is true. `ompsdk_status_reply_reports_and_closes_the_session` in `src/cards/tests.rs` asserts the close after the report card.

With Engine `ompsdk`, `ompsdk_track::launch_brief` sends the new brief to the card's session and resumes it from disk if the close poll ran first. With Engine `omp`, `launch_brief` in `src/cards.rs` opens a tmux window instead of reusing the ompsdk session.

The live state at 11:20 on 2026-11-28 matched the code. Every one of the 24 dispatches recorded from ompsdk cards went back into the card's own session. The daemon held two sessions. `01a222fb` was running a gate that its Plan into + Act brief had started, and the other was this investigation. The four other entries in `ompsdk-sessions.json` were `loaded: false`. They came from skipped report cards, and the poll never touches them. No process outside those two sessions carried a `PI_SESSION_FILE` for an ompsdk session. The stale pool child, PID 1754931 at about 1.9 GB, held only `01a222fb`. It exits once that turn reports and triage closes the session.

Two behaviors stay as they are. A skipped, acknowledged or omp-dispatched report card leaves its released entry in `ompsdk-sessions.json`, which costs no daemon call, and `close` and `open_cli` remove it. A skipped ompsdk ask or plan card leaves its session waiting on the question, because the skip route writes only a `swipe` row. That session has not finished. It falls outside this check.

## DSH engine removed (2026-11-28)

Triage no longer has a dsh engine. The dsh bridge, the dsh tracker, the dsh web UI and Emacs paths, and the `/v1/dsh/*` routes are gone. Engine parsing accepts `omp` and `ompsdk` only. `/v1/models?engine=dsh` and a launch with engine `dsh` return 400. Nick retired DSH and moved autorules to ompsdk.

Old dsh rows keep `engine: "dsh"` as text. History renders them as plain cards. The `launched dsh:*` clause in the pane-closed query is dropped. Those rows no longer count as closed panes.

`ompsdk_track.rs` now owns `PlanChoice`, which `dsh_track.rs` used to define. `src/server/tests.rs` adds `models_refuse_the_retired_dsh_engine`. Emacs drops `triage-delegate-dsh` and the dsh peek and send paths, and keeps `triage-delegate-omp`. `ui/sw.js` moves to `triage-shell-v36`.

Commit `6ebf368` reached `origin/master` on top of `31e9443`. The worktree was a temporary branch worktree used for the install step.

The gate passed on the final tree. `cargo test --release` passed. The node checks passed. `node --test tests/*.test.js` passed 136 tests. `tests/smoke.sh` passed. `cargo clippy --release` passed with no warnings. `make -C emacs check` passed 77 tests.

Two expectations changed. A brief with a blank note now has one blank line before `## References`, because the note slot moved into `direction_of`. The plan-mode sheet test now expects the omp executor label and levels for the ompsdk sheet, because the dsh-only effort-wait path is gone.

The README "Scope and limits" paragraph already ended mid-sentence on origin/master. It is unchanged here.

## Ompsdk continuation restores launch model (2026-11-28)

Nick reported that his Plan into launches did not seem to work. New ompsdk sessions used the planner until plan approval, then switched to their execution model. A Plan into brief dispatched to an existing ompsdk session reused the last turn's model. `launch_brief` set plan mode but never reapplied the launch model or thinking. The next plan ran on the previous model, often the execution model. Transcripts `01a220bf`, `01a21deb` and `01a2187e` show the bad continuation. tmux `omp --plan-yolo` handoffs worked through `plan-yolo-handoff`.

`src/cards/ompsdk_track.rs` now routes new turns through `begin`. For Plan and Plan into, `begin` sets plan mode. It applies the launch model and thinking before each new prompt. A brief steered into a running turn remains unchanged. `src/cards/tests.rs` adds `ompsdk_brief_into_a_session_that_ran_plans_on_the_launch_model`. The test passes with the fix. Reverting the source makes it fail because the second turn does not set `openai/gpt-x` before its prompt.

`README.md` documents this continuation behavior. Dsh Plan and Plan into help now names omp's plan role in `ui/app.js` and `emacs/triage-card.el`. `ui/sw.js` moves to shell cache v35. `/home/magicuser/.claude/skills/triage/SKILL.md` now says the live daemon and dsh planner use `@plan`.

`cargo test --release` passed 459 tests. `node --test tests/*.test.js` passed 139. `tests/smoke.sh` and `cargo clippy --release` passed. `make -C emacs check` passed 79 tests.

Commit `31e94436007ad33c859c7036e3a95d95752bc118` reached `origin/master`. I installed the release binary and restarted `triage.service`. It returned active. `/v1/models?engine=ompsdk` reported default mode `plan-into` and model `@plan`.

On `127.0.0.1:7340`, a temporary `@smol` goal session produced a report card, then a Plan into brief. The second user prompt switched its transcript to `magpie/group/planner`. After omp approved the plan, the session switched back to `magpie/group/gpt-6-luna`. The plan executed `printf` and reported `TRIAGE_CONTINUATION_PROBE`. Dispatch handled the first card. I closed the final report card.

Chrome showed dsh Plan and Plan into help with `@plan` at desktop `1280x800` and mobile `390x844`. The help block had no horizontal overflow at either viewport.

## Ask cards show each question with its own context (2026-11-28)

Nick's brief asked for a place to see each question's question, answer and diff on both clients, instead of one Situation holding the whole form. The old parser squashed every form's text into `HtmlAskForm::context`, `add_ask_card` truncated it to 1200 characters as the card's Situation, and every step fell back to that card star. Ompsdk form questions showed only schema data, with option `const` values as labels.

`src/omp.rs` now reads a form the way omp 19.2.1's own dialog does (`Pu` names a field, `rvt` gives it context, the TUI prints the context above the question). A `FormReader` splits the form into sections and blocks (text, `<pre>`, list, table, field) in document order, records where each field's first control sits, and marks text written between a field's options. A field's question is its own label, then the last text before it, then its fieldset legend, then its only option's label, then its name. Its context is every block since the question before it, minus blocks that repeat the question or legend, with `<pre>` as a fenced block, lists and tables as GFM, and bold, italic and code marks kept. The form's intro is its text before the first field outside any fieldset. `Question` gained a `context` field with a serde default, and `HtmlAskForm` carries `intro` in place of the squashed text.

`add_ask_card` gives every step its own star: the legend as the label, its context as the Situation, and omp's question text as the Task when the two differ. The card keeps the intro for its review step. Legacy `questions` asks, dsh cards and askDialog elicitations keep their old shape. `dispatch_brief` lists each question with its own context in `## Body` when the card has no body.

Ompsdk form elicitations read the HTML form from the session's transcript when the schema's question keys match the form's field names, so a form question shows the same per-question step as a tmux card. Option labels come from the schema `title`, the answer content still sends the `const`, and a value in the schema `default` marks its option recommended.

On the web, a step that carries its own star no longer clamps its Situation, so its context and diff stay in reach. `.md pre` wraps (`white-space: pre-wrap`, `overflow-wrap: anywhere`) so a wide diff line reads on a phone, and `ui/sw.js` moves to `triage-shell-v34`. The Emacs render needed no change, because it already prefers a question's own star and uses its label as the step title.

Tests: `html_ask_gives_each_question_the_text_since_the_one_before` and `html_ask_names_fields_like_omp` cover the reader, while `html_ask_turns_each_fieldset_into_a_question_and_control` now pins each question's text and context. `html_ask_questions_show_their_own_context` asserts two steps' labels, situations and tasks plus the dispatch body, and `ompsdk_form_ask_shows_each_question_with_its_own_context` asserts an elicitation matched to its transcript form, the option titles, the recommended default and the accepted content. The ompsdk ask test expects the titles `Red` and `Blue`, and `tests/multi-question-ask.test.js` pins that a step shows its own Situation and the review step shows the card's. All three behavioral tests failed on the old source.

The full gate passed on the final tree: `cargo test --release` (449 unit tests and nine integration tests across five binaries), both `node --check` runs, 139 Node tests, the debug build with `tests/smoke.sh`, `cargo clippy --release` with zero warnings, and 79 ERT tests with byte compilation and checkdoc. Commits `9a439fd` and `a8972f2` are on `origin/master`. `triage.service` restarted with its unit file unchanged, and the deployed binary at `~/.local/bin/triage` matches the release build at SHA-256 `bc8316d3`.

Live checks. An ompsdk session on `/tmp/triage-ask-live` asked with a two-edit form. Its card showed the legend as the title, the intro as its Situation, its own OLD/NEW pre block on step 1 and the ADD note on step 2, with HTML option labels and Approve recommended. Reject then Approve on the web sent `f1: Reject` and `f2: Approve`, and the session replied `Finding 1: reject` and `Finding 2: approve`. A plain omp pane then asked a question of its own about a real README in that directory. At 390x844 with touch, step 1 showed the OLD/NEW lines in monospace above its options, step 2 showed its own ADD line, and the review listed `Reject` over `Edit 1` and `Approve` over `Edit 2`. Sending typed both answers into the pane, whose transcript recorded `Reject` and `Approve`. The `emacs -Q --batch` render of a third card from the same form, loaded from `~/Documents/projects/triage/emacs`, showed each step's own Situation and its review rows. omp's ask gate refused the first synthetic form (`Rule 5`) until the form asked about a real file with real context. The main checkout stays at `4a33c61`, because another session's uncommitted `README.md` edit blocks a fast-forward and `git stash` is refused in that checkout.

## Phone layout gives the card and the session sheet more room (2026-11-26)

Nick asked for the phone layout of the triage card and the session sheet to stop wasting space. At 390x844 the old layout gave an ask card's body 418px of the 844px screen and an info card's body 347px. The dock wrapped to two to four rows, 101px to 195px tall. The card head took 245px to 268px. The new-session form needed 1112px inside a 742px sheet. Start sat below the fold.

Every change sits in the `max-width: 639px` block of `ui/style.css`. Wider screens keep their layout. The card runs edge to edge. Its outcome shares the deck rail's row above an 18px title. The title's Show more button covers the clamped title instead of taking a row. A tap on the title opens it. Section Show more and Copy sit on the heading row. A clamped preview keeps three lines at line height 1.5. The final reply scrolls with the card body, as it already did on touch tablets. The dock is one row. Its primary action holds the right end. The other actions scroll sideways under a fade.

The session sheet fills the screen, as the tablet sheet does. The prompt shares its label row with the microphone and Attach image, then takes the height the options leave. Field labels sit in an 88px column beside their fields. Mode and Task drop their visible labels. Task also drops its help line. Mode keeps its help, because that line says whether a plan waits for review. Start sticks to the bottom of the sheet. Segment padding drops to 4px so the five Task buttons fit at 320px.

At 390x844 a finding card's body now gets 613px, its head 125px and its dock 57px in one row. The sheet shows every option without scrolling and gives the prompt 170px. At 320x568 the sheet scrolls, while Start stays on screen and the Task buttons fit.

In `tests/ui-checks.js`, `mobile-card` now checks that the dock is one row, that overflowing actions scroll and that the body gets at least 60% of a screen 700px or taller. It no longer checks for full dock rows. `sheet-text` adds phone checks that Start shows without scrolling, that the sheet needs no scrolling at 700px tall and that the Mode and Task buttons fit the width. On the old stylesheet `mobile-card` failed with "the dock holds one row of buttons (706,750,794)" and `sheet-text` failed with "new session: Start shows without scrolling" at 390x844, and both failed again at 320x568. Both pass on the new stylesheet. `ui/sw.js` moves to `triage-shell-v33`.

The full gate passed on commit `92fd82b`, which is on `origin/master`. It covered `cargo test --release` (453 tests across six suites), both UI `node --check` commands, 139 Node tests, the debug build with `tests/smoke.sh`, release clippy, and 79 ERT tests with byte compilation and checkdoc. `triage.service` restarted with its unit file unchanged. The deployed binary at `~/.local/bin/triage` matches the release build at SHA-256 `45eef1b3`. The live `/sw.js` serves `triage-shell-v33`, and the served `/style.css` matches the worktree copy.

On the live inbox with audit cards, `mobile-card`, `sheet-text`, `sheet-keyboard`, `page`, `header`, `long-title`, `card-status`, `card-keys`, `picker`, `finding-other`, `plan-into`, `session`, `dictation` and `compose-stays` passed at 390x844. `mobile-card`, `sheet-text`, `page`, `header` and `long-title` passed at 320x568. `sheet-text`, `page`, `header` and `card-status` passed at 1440x900, and `sheet-text`, `page`, `header` and `tablet` at 820x1180. The `portrait` and `dimensions` scenarios need an open pane peek, and `plan-approval` needs a pending plan card in the queue. All three stayed out of this run.

## Triage plans on the magpie planner group (2026-11-26)

Nick asked for the magpie `planner` group to be triage's default model. The group is omp's `plan` role. Its classifier reads the user's message and sends the turn to Kimi K3.1, Opus 5.5 or Fable 5.2.

The live unit now starts the daemon with `--model @plan`, where it had `--model @opus`. Every launch that names no model uses the group, goal sessions included. The dsh planner constant moved from `@opus` to `@plan` too.

Two things in triage stood in the way. omp refuses `--plan=@plan:xhigh`, a plan role that names itself. `launch_flags` now leaves `--plan` out for `@plan`. An ompsdk plan session's first prompt was "Read the brief at PATH and carry it out.", which gave the classifier only a file path to judge. The prompt now quotes the start of the brief's task after that sentence, up to 1,500 characters. The quote leaves out triage's own instructions. With them in, the classifier sent every sample brief to Opus or Fable and skipped Kimi.

The full gate passed on commit `b64fba8`, which is on `origin/master`. It covered `cargo test --release` (453 tests across six suites), both UI `node --check` commands, 139 Node tests, the debug build with `tests/smoke.sh`, release clippy with warnings denied, and 79 ERT tests with byte compilation and checkdoc. The deployed binary matches the release build by SHA-256.

A live Plan launch on a throwaway folder ran on `group/planner`, and magpie served it from Kimi K3.1 at `max`. Its plan card arrived and I closed it, which ended the session. Nine sample briefs in the new prompt shape routed as intended eight times. The miss was a hard race-condition brief that went to Opus, where Fable was intended.

The omp tmux engine is unchanged. Its plan launch attaches the brief as a file, which the classifier already reads. Its goal launch still sends only the brief's heading.

## Triage rebuilds forgotten ompsdk sessions from their cards (2026-11-25)

Nick reported that Open in CLI failed on a reloaded card with `ompsdk session is no longer tracked`. The card kept the session id, directory and title, but `close`, `released` and `open_cli` removed its entry from `ompsdk-sessions.json`. The report card remained in history and Reload made a queued copy, while the handler required the removed entry.

The tracker rebuilds session state from card metadata for dispatches, final-report requests and ask or plan answers. It checks the omp lease before adopting the session, allowing another CLI window to keep control. Open in CLI uses the rebuilt directory and title. A continuation from a rebuilt entry omits the brief path.

Regression tests cover a reloaded card opening in CLI after Close, and dispatch after state removal, including refusal when another omp holds the lease. Both tests failed against the previous tracker with `ompsdk session is no longer tracked` and passed against the fix. The server test that pinned that failure was narrowed to the still-invalid non-ompsdk card case.

The live repro used a disposable ompsdk session. Before deployment, Close, Reload and Open in CLI returned the same error as Nick's card. After deployment, Chrome Open in CLI on that reloaded card showed no error and returned `opened in cli %449`. Tmux resumed the matching transcript in the probe directory. I checked the Chrome views at 600x600 and 1440x900. I then closed the CLI pane, and omp reported an empty lease.

The full gate passed. It covered `cargo test --release` (452 tests across six suites), release and debug builds, both UI `node --check` commands, 139 Node tests, `tests/smoke.sh`, release clippy with warnings denied, and 79 ERT tests with byte compilation and checkdoc. Fix commit `0e13b21` is on `origin/master`. The deployed binary matches the release build by SHA-256. The live service retains its existing engine, model, thinking, session and host flags.

The first disposable probe failed to read the files the user named and stopped with an incomplete report. I closed its tracked information card after the repro and removed its probe files.

## Plan-into plans stay out of the inbox, and Approve defaults to the smol role (2026-11-24)

omp's `modelRoles` moved to a new provider (the magpie gateway, at Nick's request) while the triage pool's `omp acp` child kept the model list it started with. Triage reads a role from `config.yml` at approval time and checks it against the session's model options, which come from the running child. Every plan-into approval then failed with `unknown model`. After eight tries each plan fell back to a card, and the tries stopped. The planners proposed again every five minutes, because their `propose` call ran under a 300-second limit. omp kept each earlier review open, and each one got its own card. Eleven sessions put 59 plan cards in the inbox. Nick said these sessions "were all launched as plan into, meaning that i shouldn't see their cards again". He also asked for the smol model as the default Execution model on a Plan ready card, in place of the planner model.

Three rules now cover it, in `src/cards/ompsdk_track.rs` and `src/cards.rs`.

- Triage approves every plan review of a plan-into session, the first on the launch's execution model and a later one on the model the session already runs on. A failed approval keeps trying with waits that double up to ten minutes. The card after eight failures still appears, because it is the only sign of the failure. It closes once a try works.
- Only the newest open plan review of a session gets a card or an approval. An approval accepts the earlier reviews first. An open review used to keep `tend` from settling the session, which held its report back.
- Approve without an execution model runs the plan on `@smol`. On ompsdk that needs a `smol` entry in omp's `modelRoles`, and without one the plan stays on the planner. On a pane the slider moves to `smol` when the review offers it. dsh is unchanged. The web and Emacs labels read `omp smol role`.

The `auto_approved` field of `ompsdk-sessions.json` is gone, because nothing reads it now.

The gate passed on commit `09e7935` in a clean worktree of `origin/master`. It ran `cargo test --release` with 439 unit tests and five integration targets, 139 Node tests, both `node --check` runs, `cargo build` with `tests/smoke.sh`, release clippy with no warnings, and 79 ERT tests. The commit is on `origin/master`. The binary is installed and `triage.service` was restarted with twelve sessions held, which all came back.

A live check followed on a Plan session whose planner ran on Haiku. Its plan card showed `Execution model: Default omp smol role` in Chrome at 1440x900 and at 390x844. Approve in the web UI with no model recorded `@smol`, and the session's next request ran on the smol role's model. The running Emacs was not reloaded. Its label changes at the next `triage-reload`.

One thing stays open in omp. A killed `propose` call leaves its plan review pending in the ACP child. Triage now hides and accepts those, but the request itself should end with the call.

## PII and credential scrub, README quick start (2026-11-24)

Nick asked to make sure the project holds no PII or credentials and to improve the README. Audit covered every tracked file and all 191 commits. It found no access keys, tokens, private keys, passwords, third-party addresses, phone numbers or home paths belonging to anyone but the author. `briefs/` and `worklog.md` are gitignored local runtime data; they scanned clean of credentials and addresses.

Scrubbed: `emacs/triage.el` author email now uses the GitHub noreply address already in `Cargo.toml`; the ERT home-path fixtures use `/home/user` and `/Users/user`; the real tailnet host in this local worklog became `fedora.<tailnet>.ts.net`. Author name, handle and repository URL stay, since they are the license and package attribution.

README gained a contents list, a How it works diagram, and a runnable Build and install sequence with Requirements moved ahead of it. Merged lines that rendered as one paragraph in Web inbox and Emacs inbox are split.

The full gate passed on the working tree: 417 Rust unit tests across six suites, five integration targets, 138 Node tests, both `node --check` runs, `cargo build`, `tests/smoke.sh`, release clippy with zero warnings, and 77 ERT tests with byte compilation and checkdoc. The branch was rebased onto the latest `origin/master`, so commit `4a33c61` sits alone on top of `3ac9a83` with no divergence, and that commit was pushed to `origin/master` as a fast-forward. The other session's README edits stay uncommitted. An `autostash` entry remains in `git stash list` because the shared-checkout policy blocks dropping it; it holds no work that is not already in the tree.

## The live daemon defaults to the ompsdk engine (2026-11-23)

Nick asked, "i want triage default engine to be ompsdk." The live unit `~/.config/systemd/user/triage.service` now runs `triage serve --engine ompsdk` with its other flags unchanged, so a launch that names no engine runs in the ompsdk daemon's `triage` pool. The repository default stays `omp`, because ompsdk needs `ompsdkd.service` and the repository ships neutral defaults.

The server now treats omp and ompsdk as sharing model selectors and thinking levels. `/v1/models?engine=omp` therefore returns the daemon's `@opus` and `xhigh` settings while the daemon runs ompsdk. The web and Emacs sheets resolve Default to the daemon engine and hide the tmux session picker for dsh and ompsdk. The published README documents these contracts. The chezmoi source and live triage skill say `--engine ompsdk`; the skill change is local in chezmoi commit `8dc8598b1c372c858c2741eda52ea540ddb1acbb`.

The Rust release suite passed with 412 unit tests and nine integration tests across five binaries. All 138 Node tests, two node checks, smoke test on port 7393, denied-warnings release clippy and 77 ERT tests with byte compilation and checkdoc passed. Triage commit `d51c1afe28a0bcb3ef80f19ffbd40afc91eeedd4` is on `origin/master`. The release binary and `~/.local/bin/triage` match at SHA-256 `558c8d36f552a27f959659f72d6963379f913ee4a3f5be5781942c883a98a3b1`.

After restart, `/v1/models` returned `{"engine":"ompsdk","default":"@opus","default_thinking":"xhigh"}` and `/v1/models?engine=omp` returned `{"engine":"omp","default":"@opus","default_thinking":"xhigh"}`. Chrome at 600x600 and 1440x900 showed Default ompsdk with the tmux picker hidden on initial open and reopen. A disposable launch could not start: ompsdk reported `ompsdk: draining`. The daemon has three sessions marked prompting with one pending request each, including this triage session; it rejected status and `session/list` RPC requests as the sessions did not settle. I left `ompsdkd.service` untouched. The main checkout could not fast-forward because an unrelated session has local README edits; I updated its `/v1/models` row without touching those edits. Emacs compilation passed. No Emacs server socket was running for reload.
## The web inbox follows the system light or dark setting (2026-11-24)

Nick asked, "can you make traige webui automatically take system dark/light mode." The inline head script preferred a `triage-theme` value saved in local storage. The theme button saved its choice. The page did not listen for system appearance changes. A manual toggle then overrode the system on later loads.

The head script in `ui/index.html` now selects `prefers-color-scheme` on every load. `ui/app.js` follows its change event and keeps the button as a temporary page override. It no longer reads or writes the old saved key. `ui/sw.js` advances to `triage-shell-v31` so installed copies receive the new shell. `tests/theme-preference.test.js` checks system selection at load, live changes after a toggle, and the absence of writes. `README.md` documents the behavior.

The full gate passed after commit `87e65b5582efcc6599c3c0e6564f38ba47ce92ca`. It covered all 410 Rust unit tests, five integration targets, 137 Node tests, three `node --check` calls, `tests/smoke.sh`, 76 ERT tests with byte compilation and checkdoc, and `cargo clippy --release` with zero warnings. Docs commit `01c519690d7c1176c8e60fd1132a289950b178c6` is on `origin/master`. The deployed binary at `~/.local/bin/triage` matches the release build at SHA-256 `ef7f41f88bebb9b75dd8e8d4806c4a1dbe32cd7603f126f9387114afef9cfc40`. `triage.service` is active, and `/v1/queue` returns 200. The main checkout could not fast-forward because its `README.md` contains local edits from another session. Those edits remain intact.

Chrome on `https://fedora.<tailnet>.ts.net:7340/` showed dark `rgb(10, 10, 10)` with theme color `#0a0a0a` on desktop and mobile. Light mode showed `rgb(242, 244, 247)` and theme color `#f2f4f7` on both. A saved `triage-theme=light` value did not override dark mode on reload. The open page changed with system changes, including after the temporary toggle. Screenshots showed coherent inboxes at 1440x900 and 390x844 in both modes. Chrome no longer has the temporary storage value or test tab.
## Triage and autorules run omp sessions through one ompsdk engine (2026-11-23)

Nick asked for a headless engine that hosts many omp sessions in one long-lived process instead of one omp runtime per tmux pane, to save RAM and startup time. He accepts losing the live CLI view. Triage must offer an action that restores any such session into a normal `omp` CLI in a tmux window at exactly the point it reached. He then asked for the autorules omp runs to use the same engine. He wants it stable, mature and light on resources. It need not follow the dsh bridge contract. He asked for a plan first. The build waits on his approval.

### Measurements

The live machine ran 26 omp processes (agent panes, eval workers and daemon brokers) with 4330 MB PSS, 3975 MB anonymous memory and 7782 MB more swapped out. Each interactive pane used 50 to 460 MB of anonymous memory. The worst also had 3.2 GB in swap. A probe of `omp acp` 19.1.1 measured 192 MB RSS with no session, 314 MB with one, 349 MB with 10 and 444 MB with 30 idle sessions. That is about 4.5 MB for each idle session after the first. A warm `session/new` took 154 to 212 ms against 462 ms for the first. With `BUN_OPTIONS=--smol` the idle server used the same 191 MB RSS and 102 MB of anonymous memory as without it. The spike below measures sessions with real history, which the probe did not.

Autorules ran 121 omp sessions in the seven days to 2026-11-23, counted from the session directories under `~/.local/share/autorules-*`. The median run took about four minutes. The slowest tenth ran longer than 39 minutes. At most three runs overlapped. Averaged over the week, autorules kept less than a fifth of one omp runtime alive, because each `omp --print` process lives only while its run does. The autorules pool starts on demand and exits when idle, because a resident pool would hold 192 MB all day.

### Options

Option A, the recommendation, runs the stock `omp acp` server and makes triage an ACP client. Option B was a Bun host built on the omp SDK. Memory does not separate them, because `omp acp` builds each session through the same `createAgentSession` call B would make. The probe figures above come from `omp acp` itself. Stability does separate them. omp tagged 88 releases between 2026-09-23 and 2026-11-23. B would import internals that any of them can change, among them `initializeExtensions` from `modes/runtime-init`, `RpcGoalController` from `modes/rpc/rpc-goal` and copies of ACP's private plan handlers. A depends only on ACP v1, a public protocol with official Rust types in the `agent-client-protocol-schema` crate. Zed, JetBrains, Neovim and Emacs agent-shell speak it. Orca and Sikemux already drive omp through it. A also keeps every new line in Rust, while B needed a TypeScript exception to the Go and Rust rule.

ACP covers most of what B would have built by hand. `initialize` advertises session list, resume, close and fork (`acp-agent.ts`). Sessions expose model, thinking and mode as configuration options. Plan proposals and extension dialogs arrive as form elicitations, because ACP runs extensions in mode `rpc` with a UI context that turns `confirm` and `formDialog` into elicitations (`#configureExtensions`). Protocol defaults pin only settings nobody configured (`applyProtocolDefaults` in `main.ts`). Nick's `config.yml` values for advisor, memories and tasks still win.

ACP leaves out goal mode, because `/goal` has only a TUI handler in `slash-commands/builtin-modes.ts`. Triage supplies the continuation itself. When a turn ends without an `ENVOY_STATUS` line in its reply while every elicitation is answered, triage prompts the session to continue the brief, up to a cap.

The other options save less. `--smol` saved nothing in the probe. `omp --mode rpc` still runs one runtime per session. Closing idle panes and resuming them with `omp --resume` on demand is the most stable option and keeps the CLI view. It saves only idle sessions, though, while each running one still pays a whole runtime. It stays the fallback if the spike fails.

A single `omp acp` process for triage and autorules together would save the most memory. ACP reads the client's elicitation capability once per connection (`#createNewSessionRecord` in `acp-agent.ts`). Triage declares form elicitation for its ask cards, which would hand autorules runs an ask tool their `--print` runs never had. Every session in an `omp acp` process also runs bash with that process's environment. Autorules starts omp with an almost empty environment, while triage sessions get Nick's full one. One crash would stop triage sessions and autorules runs together. The engine runs one `omp acp` process per pool for these reasons.

### Engine

`ompsdkd` is a Rust daemon in a new repository at `~/Documents/projects/ompsdk`, pushed to a private Forgejo remote. It runs under its own systemd user unit and listens on `$XDG_RUNTIME_DIR/ompsdk/sock`. Its socket directory is mode 0700. The daemon accepts only peers with Nick's uid, which it checks with `SO_PEERCRED`. The name stays `ompsdk` because Nick uses it, although the engine wraps `omp acp` and imports nothing from the omp SDK.

Clients speak plain ACP v1 over the socket, which keeps the protocol the only contract between the engine and its clients. A client names its pool and its session lifetime in `_meta.ompsdk` on `initialize`. The daemon sends `initialize` to each pool child once, declaring that pool's client capabilities, and answers every client's `initialize` from the cached response. It rewrites request ids per client. It binds each session id to the client whose `session/new`, `session/load`, `session/resume` or `session/fork` returned it. Every session update and every agent request then goes to that client by session id.

An attached session belongs to one client connection. When that connection closes, the daemon sends `session/cancel` and then `session/close`. A Dagu timeout or abort that kills a rule step then stops its session too. A durable session outlives its client. While the client is away the daemon keeps the session's unanswered agent requests and replays them when the client reconnects and resumes the session.

Each pool starts its `omp acp` child on first use and stops it after ten minutes without a loaded session. When the pool's binary changes on disk, the daemon restarts the child the next time the pool is idle. A new omp release then lands between turns, never inside one. `ompsdk drain` makes every pool refuse `session/new`, waits for running turns to end and then lets the daemon restart. Autorules runs that start during a drain fall back to their own omp process. When a pool child exits, the daemon fails that pool's pending requests with an error and starts a fresh child on next use. `ompsdk status` lists each pool's process, memory and sessions.

### Pools

`~/.config/ompsdk/pools.toml` defines two pools. Both run the global `omp`. On Linux `~/.local/lib/autorules/omp` is a second hard link to that same inode, which `au_refresh_agent` in `lib/common.sh` renews before each batch. The link exists for macOS, which refuses `open` and `exec` under `~/Documents` for a process that sshd started. Because a macOS host runs every rule through its own omp process, the pools never use the link.

| Pool | Environment | Client capabilities | Session lifetime | Session files |
|---|---|---|---|---|
| `triage` | The user unit's environment | Form elicitation | Durable | `~/.omp/agent/sessions`, where pane sessions go |
| `autorules` | `HOME`, `NOTMUCH_CONFIG` and `AUTORULES_NOTMUCH` as `au_exec_agent` sets them, plus a `PATH` that puts every rule's path prefix ahead of the standard path | None | Attached | A pool directory set with `--session-dir`, from which each file moves into its run's `.autorules-sessions` directory |

The autorules session files stay out of `~/.omp/agent/sessions`, because transcript-audit reads that tree as Nick's sessions and reads `.autorules-sessions` as unattended rule runs. Moving each file keeps a run in the autorules part of that corpus only.

### Triage engine

Triage connects to the `triage` pool with the schema crate's types and a per-boot request id prefix, which lets it ignore a response meant for its previous run. A new engine, `acp`, launches with `session/new` and `session/prompt` and sets model, thinking and plan mode through `session/set_config_option`. Pane launches pass `--plan-yolo` and `--plan-yolo-into` per session. The `acp` engine reproduces them by setting plan mode, approving the first plan proposal itself and then switching the model to the execution model. Each session is an ordinary omp JSONL file, which the tracker reads for reports and plans with the transcript code the pane tracker already uses. Asks, confirms and plan reviews come from elicitations. Triage denies confirm elicitations by default and turns form elicitations into ask cards and plan proposals into plan cards. Triage closes a session once it reports `ENVOY_STATUS` and reopens it with `session/resume` when Nick answers its card. Only running sessions and sessions waiting on an elicitation stay loaded.

Sends stay blocked, because the outbound mail guard allows a send only in mode `tui` with a UI and a main agent. The advisor remit guard moves from `process.cwd()`, which in a shared process is the server's own directory, to `ctx.cwd`. After a pool restart triage reopens each tracked session with `session/resume`. A session whose turn was cut gets a continue prompt.

### Open in CLI

Triage sends `session/close`, which cancels a running turn before it disposes the session and releases its lease (`#closeManagedSession`). Triage checks `omp session lease --json -- <id>`, then opens a tmux window with `omp --resume '<file>'`. A session that was running also gets "Continue where you stopped." as its first message, which reruns the cut turn as `--restore` would. The pane tracker adopts the window through `omp::resumes`. Triage then drops the session from the ACP engine. Streamed text that never reached the transcript is lost. Handing a session back from the CLI is out of scope.

### Autorules runs

The engine takes plain runs only. A plain run passes `au_run_agent` in `lib/common.sh` nothing past its label, leaves `AU_AGENT_EXTRA_ARGS` empty and sets none of the `AU_AGENT_*` sandbox, identity or browser-lock variables. Its path prefix must also be one of the entries on the pool's `PATH`. Plain runs come from cold-calling-leads, caller-review, etsy-ads-audit, upwork-invite, email-draft-audit and project-updates, plus the omp fallback of reply-audit, reply-sweep and supplier-prune. They made about half of last week's runs. Every other run keeps its own `omp --print` process, because its bwrap sandbox, MCP command boundary, tool guard extension, `--wait-async` flag or message id belongs to one process. Those runs come from pr-ci-fix, pr-mergeable, upwork-analysis, upwork-reply, meeting-prep, game-submit, rule-audit and transcript-audit.

A plain run calls `ompsdk run` in place of `omp --print`, with the same workspace, model, time limit, session directory and system append. `au_run_agent` finds the client at `~/.local/bin/ompsdk` and the socket under `$XDG_RUNTIME_DIR`. The client reads the prompt on standard input and prints the assistant text to standard output, which `au_run_agent` appends to the rule transcript as before. It opens the session with `session/new` in the workspace. It sets model and thinking with `session/set_config_option`, splitting a model such as `bedrock-mantle-anthropic/anthropic.claude-opus-5-5:high` at its last colon. ACP carries no per-session system prompt. An `omp acp` process resolves the append once at launch for all its sessions (`main.ts`). The client sends the system append ahead of the rule prompt in one `session/prompt` instead, the way `au_run_dsh` already does. It approves every `session/request_permission`, matching `--approval-mode yolo`, and cancels the turn at the time limit. When the turn ends it closes the session and moves the JSONL file into the run's session directory. `au_run_agent` then reads the verdict and token usage from that file unchanged.

`ompsdk run` exits 69 when the engine cannot open a session, before any prompt is sent. `au_run_agent` then runs the same attempt through `au_exec_agent` and logs `via=omp`. Every other failure exits with an error code as `omp --print` does and goes through the rule's existing failure handling. Dagu kills a timed-out or aborted step's process group. That closes the client's socket, which makes the daemon cancel and close the session. A host without the daemon, such as a macOS host, runs every rule as today, because `au_run_agent` finds no socket. `AUTORULES_OMP_ENGINE=omp` forces the per-process path on any host, the same way the per-rule `AUTORULES_*_ENGINE=omp` switches work today.

The gain for autorules is small. Because overlaps were rare, the RAM saving shows only at peaks of up to three runs. The cold-calling-leads rule reviews its chunks one after another. The whole burst then reuses one warm process.

### Build order

1. Run the spike in the gate below. Stop and report to Nick when a criterion fails.
2. Build the `ompsdk` repository with the daemon, `ompsdk run`, `ompsdk status`, `ompsdk drain`, the pools file, the user unit and an install script. Its tests run the daemon against a fake ACP agent and cover id rewriting, session ownership, replay for durable sessions, cancel and close for attached sessions, and pool exit and idle restart.
3. Build triage's `acp` engine, Open in CLI and the advisor guard change against the `triage` pool.
4. Change `au_run_agent` in autorules to send plain runs through `ompsdk run` with the exit 69 fallback. Extend the `au_run_agent` stub tests in `deploy/verify-rules.sh` for both paths, and update the autorules README runtime layout and the dagu skill.
5. Run `cargo test` in ompsdk, the full triage gate from its README, and `./deploy/verify-static.sh` and `./deploy/verify-live.sh` in autorules. Then run one plain rule side by side with `TRIAGE_URL` unset, as `references/rare-workflows.md` in the dagu skill describes.

### Gate before building

The spike must show that ten triage sessions with real history use less than half the memory of ten panes. It must also show that `omp --resume '<file>' '<message>'` continues the same file and session id in tmux. The daemon must keep a triage session through a triage restart mid-turn and replay its pending elicitation. The continuation must stop at the first reply that carries `ENVOY_STATUS`. A plan-yolo launch must reach its execution model through configuration options, including a role such as `@smol:medium`.

In the autorules pool, two concurrent sessions in different workspaces must each run bash in their own workspace and on their own model. A comment in `createAcpSessionFactory` (`main.ts`) says each ACP session holds process-wide effects such as `worktree.base` and request limits until it is disposed. The two-session check covers those as well. Killing an `ompsdk run` client must stop its turn within two seconds. A plain rule run through the engine must leave the same verdict line and token count in its session directory as the same rule run through `omp --print`. The spike also records the startup time an engine run saves over `omp --print`.

### Decisions for Nick

Nick approves option A or picks the idle-pane fallback. He also decides whether confirm elicitations stay denied or become approval cards, and whether the ACP engine becomes triage's default.

## The sheet keeps its last row above the tablet keyboard (2026-11-23)

Nick's report was "On tablet my last row of button is cut off. fix"

Every measured window size kept its buttons inside the window. The sheet at 744x1133, 768x1024, 810x1080, 820x1180, 1024x1366, 1024x768, 1080x810, 1133x744, 1180x820 and 1366x1024 showed every button inside the window with the form at its natural height. The card dock fit at 640 to 1180 wide, wrapping to two rows below 820 with the last row still inside the card. A window 481 to 500px tall cut the Task row and Start at the fold because the form scrolls.

That is the shape the keyboard makes. The on-screen keyboard shrinks the visual viewport without resizing the page. A page and sheet sized to `100dvh` keep their bottom rows behind it. Because its content fits, the sheet at 1180 tall does not scroll at all. Those rows could not be reached while the keyboard was up. The card's note field has the same problem. Its dock is the last row of buttons a note leaves behind the keyboard.

`ui/app.js` now mirrors the visual viewport into CSS. `syncViewport()` runs at load and on every window and visual viewport resize or scroll. When the visual viewport is at most 75% of the window and the page is not pinch-zoomed, it sets `--vvh` and `--vvt` from the visual viewport and adds `compact-viewport` to the root. `ui/style.css` shrinks the page to `--vvh`, pins an open `dialog.modal` and `dialog.sheet` inside the visible area, and sizes `#compose` to `--vvh` minus 24px. With no keyboard the values equal the window and nothing moves. `ui/index.html` adds `interactive-widget=resizes-content`, which makes Chrome and Android resize the page for the keyboard instead of overlaying it.

The new `sheet-keyboard` check mocks `visualViewport.height` at 45% of the window and opens the sheet. It asserts the sheet and the page end above the mock keyboard. The field keeps its four rows and the form scrolls. Start and every button end above it too. It passed at 820x1180 with 4 lines, at 1180x820 with 16.7, at 1024x768 with 17.5, at 390x844 with 4 and at 1440x900 with 16.4. `sheet-text` kept its counts at every size. A screenshot of the compact state at 820x1180 showed the sheet ending at 519px with the page at 531px.

`ui/sw.js` advances to `triage-shell-v29` so an installed PWA picks the shell up. `README.md` says the page and an open sheet shrink with an on-screen keyboard, which keeps the last row of buttons and Start above it.

The full gate passed on the committed tree: 384 Rust unit tests, the five integration binaries, 136 Node tests, the three `node --check` runs, `tests/smoke.sh`, 75 ERT tests with checkdoc, and `cargo clippy --release` with the existing 36 warnings. Commit `5a675b3` is on `origin/master`, and `git status -sb` reads `## master...origin/master` with nothing ahead. The deployed `~/.local/bin/triage` matches `target/release/triage` at SHA-256 28156f81571933bd0637f49424c4e6c9bbe284b8bcc05a63f4555f4d7a6f22cb. `triage.service` is active, the queue answers 200, and the served `style.css`, `index.html` and `sw.js` carry the new rules and `triage-shell-v29`. Live, `sheet-keyboard` and `sheet-text` passed at 820x1180, 1180x820, 390x844 and 1440x900.

## Priority 5 is the Reading list (2026-11-22)

Nick asked for a new lowest triage priority for the cards he reads by hand when he has time, as material for a later improvement or audit, and for every Upwork apply card from the daily Upwork audit rule to move there. He asked for a well-chosen name.

The tier is priority 5, the floor of the 1 to 5 scale. A tier at 3 would have sorted beside every session report card, every autorules summary card and the Apply digest, and moving those to 2 would have reordered the whole deck. Both inboxes print `Reading list` in place of `P5`. The number never shows on a card in the tier. The name avoids Later, Review, Audit, Digest and Backlog, which already name other things in triage.

`ui/app.js` in `facts()` shows the name for priority 5, `emacs/triage-render.el` in `triage-render--facts` does the same, and line 3 of `README.md` defines the tier. On the autorules side, `PROPOSAL_CARD_PRIORITY` in `lib/autorules-report.py` moved from 2 to 5. `proposal-cards` posts every applied and skipped proposal card to the Reading list, and its contract test asserts the new priority. The rule's own finding cards stay at 2 and its summary card stays at 3. The 298 proposal cards in the live history stay at 2, and no queued or deferred card needed the move.

### Evidence

The triage gate passed on a clean worktree of `f4bc425`. It ran `cargo build --release`, `cargo test --release` with 384 tests in the main target, `node --check` on the three UI files, 136 Node tests, `tests/smoke.sh`, `cargo clippy --release` with the 36 warnings that were already there, and `make -C emacs check`. The Emacs batch check printed `Reading list` for priority 5 and `P2` for priority 2.

A scratch daemon on port 7392 took 53 real proposal cards from Apply's claims. Its queue put a later priority 3 card first and reported priority 5 for every proposal card. Chrome showed `P3` on the priority 3 card and `Priority Reading list` on an `Upwork applied:` card at 1280x800, then `Reading list` with the fact labels hidden and no horizontal overflow at 600x600.

The autorules commit `cf40052` is on `origin/main`. Its gate ended `all checks passed` on that tree, `install.sh --host-only` installed it, the installed `autorules-report` equals the commit, and `verify-live.sh` ended `all checks passed`.

The live service is active on the new binary, whose sha256 equals the gate worktree build, `/app.js` carries `Reading list` once, and `/v1/queue` answers 200. An Emacs server socket never answered for the client reload. The batch check covers that code.

## The session sheet's roomy layout reaches desktop (2026-11-22)

Nick's direction on the tablet change was "Is this a good layout for desktop too? If so do it for desktop too."

Desktop had the room and did not use it. The sheet measured 560x810 at 1440x900, because `dialog.modal` caps it at 560px and 90dvh, and its form content ran 759px against 727px visible. The form scrolled while the text field held its four rows. The width and height went to the options and the text area got 110px. The sheet already took nine tenths of the height as a focused composing surface. The tablet layout fits it and the design does not change.

`ui/style.css` moved the sheet height, the head padding, the flex form, the growing text field, the three-column Engine row and the hint padding out of the `(pointer: coarse)` block into `(min-width: 640px) and (min-height: 481px)`. The sideways split moved to `(min-width: 960px) and (min-height: 481px) and (orientation: landscape)`. The 44px touch targets stay on coarse pointers only. The card spacing rules in the coarse block did not move.

`checkSheetText` in `tests/ui-checks.js` now reads `filled` and `split` from those window queries and checks the 44px targets only when the pointer is coarse. `README.md` describes the window widths instead of touch tablets.

At DPR 1 and 2 the sheets measured 30.9, 30.9 and 28.6 lines at 1440x900, 38.6, 38.6 and 36.3 at 1920x1080, 26.6, 26.6 and 24.3 at 1280x800, 25.2, 25.2 and 22.9 at 1024x768, and 18, 22.1 and 15.7 at 960x600. An 800x600 desktop window keeps the single column and four rows because the form has to scroll. Touch measurements did not move: 21.7, 17.6 and 22.7 at 820x1180, 25.1, 25.1 and 22.6 at 1180x820, 19.8, 15.7 and 20.8 at 744x1133, and 4 lines at 390x844.

On a scratch daemon at 127.0.0.1:7393, `sheet-text`, `page`, `session`, `picker`, `models`, `compose-stays`, `dictation`, `header`, `tablet` and `mobile-card` passed at their viewports. Screenshots at 1440x900 and 800x600 showed the tall field, the options in the right column, Start at the bottom right and nothing clipped.

The full gate passed on the committed tree. It ran 384 Rust unit tests, the five integration binaries, 136 Node tests, the three `node --check` runs, `tests/smoke.sh`, 75 ERT tests with checkdoc, and `cargo clippy --release` with the existing 36 warnings. Commit `f4bc425` is on `origin/master`, and `git status -sb` reads `## master...origin/master` with nothing ahead. The deployed `~/.local/bin/triage` matches `target/release/triage` at SHA-256 f02c61118633a736761d1ecd188bf1147a2be4a74391c4dbdec4bf8b9df5637e. `triage.service` is active and the queue answers 200. Live, `sheet-text` and `page` passed at 1440x900, 1280x800, 820x1180, 1180x820 and 390x844.

Vale at suggestion level flags `MyStyle.OpenerAnaphora` on the window comment line in `ui/style.css`, as it did on the tablet comment. The rule lints raw CSS and its sentence split crosses into the media query's declarations. The flag stays as a structural false positive.

## The session sheet gives its text the room on tablets (2026-11-22)

Nick's request on a triage card: "On tablet can you make the dispatch and session window more compact so that I can fit more space into the what should the session do prompt. Same as before, keep design and functionality but conserve more space for the type area."

The session sheet's text field could collapse to its border. `.compose` is a grid with `flex: 1; min-height: 0; overflow-y: auto`, added by `c1b08cc` so a long form scrolls, and `textarea.field` carries `min-height: 0`. Auto grid rows shrink to fit the form. A form taller than the dialog took the text area's four rows and left its padding alone. The field measured 20px, which is zero visible lines, at 1180x820 touch, at 1133x744 touch, at 390x844, and in short desktop windows. It kept 119px only where nothing scrolled, such as 820x1180 portrait.

The new `sheet-text` browser check failed on the old live build at both forced viewports with `Triage UI check failed: new session: the text field keeps its four rows (0.0)`.

`ui/style.css` now sets `grid-auto-rows: max-content` on the scrolling `.compose`. Rows keep their content height, which holds the field at its rows while the form scrolls. The same rule covers the Settings dictionary text area, which shares the grid. `ui/index.html` wraps the label, the text area and the attach row in `.compose-text`, and the options in `.compose-options`. Both wrappers are `display: contents` on every other screen, which leaves the phone and desktop layouts and `ui/app.js` unchanged and lets the sideways layout give each group a column.

The touch tablet query from `3df886e` now sizes `#compose` to `100dvh` minus 12px a side and the safe areas, and turns `#compose-form` into a flex column with 6px gaps. `#compose-prompt` takes `flex: 1 0 auto` to grow into the spare height without shrinking below its `rows="4"`. Engine, Model and Thinking share one row, the empty hint reserves no padding, and the Start button sits at the bottom right. A second query, `(pointer: coarse) and (min-width: 960px) and (min-height: 481px) and (orientation: landscape)`, widens the sheet to 1200px and makes the form a two-column grid. The context strip spans both columns, the text and the attach row sit on the left, and the options column ends with the Start button at its bottom right.

At DPR 2 the check counted 21.7 lines for New session at 820x1180, 17.6 for Plan into, and 21.7 for Dispatch. At 1180x820 the three sheets measured 25.1, 25.1 and 22.6 lines with `split: true`. At 1133x744 they measured 22, 22 and 19.5, at 1280x800 24.3, 24.3 and 21.8, and at 1024x768 23, 23 and 20.5, all split. At 744x1133 portrait they measured 19.8, 15.7 and 20.8 without the split. The short 960x600 window measured 17.5, 22.4 and 13.7, and every visible button on a tablet stayed at least 44x44. The phone at 390x844 and the desktop at 1440x900 measured 4 lines for every sheet, as `rows="4"` promises. Screenshots at 820x1180 and 1180x820 showed a tall field with nothing clipped, the first options label in line with the field label when sideways, and Start at the bottom right.

The full gate passed on the committed tree. It ran 384 Rust unit tests, the five integration binaries, 136 Node tests, the three `node --check` runs, `tests/smoke.sh`, 75 ERT tests with checkdoc, and `cargo clippy --release` with the existing 36 warnings. Commit `b80a671` is on `origin/master`, and `git status -sb` reads `## master...origin/master` with nothing ahead. The deployed `~/.local/bin/triage` matches `target/release/triage` at SHA-256 4aff3f5b02a28875b4afebcc754e12e0fa8f7d7ea23538818e6f8e9e2cc6122f. `triage.service` is active and the queue answers 200.

Live on the deployed binary, `sheet-text` and `page` passed at 820x1180, 1180x820, 390x844 and 1440x900. The served `style.css` carries `grid-auto-rows: max-content` and `.compose-options`. `README.md` now describes the field keeping its four rows when the sheet scrolls. It also describes the touch tablet sheet filling the window height, the field taking the height the options leave, and Engine, Model and Thinking sharing one row there. A sideways tablet at least 960px wide puts the text on the left and the options on the right.

Vale at suggestion level flagged `MyStyle.OpenerAnaphora` on the tablet comment line in `ui/style.css`. That rule lints raw CSS and splits across the media query's declarations. The comment's own sentences open with different words. The flag stays as a structural false positive.

## The inbox page no longer scrolls (2026-11-22)

Nick's request: "fix triage webui. the main page shouldn't scroll at all. and then the card content can scroll."

A closed dialog was rendering in the page. `ui/style.css` gave every `dialog.modal` that holds a `form.compose` the value `display: flex`. A display value in the page's own stylesheet beats the browser's `dialog:not([open]) { display: none }`. The closed session and settings sheets sat below the inbox as invisible boxes. Their form controls stayed reachable by Tab. On the live build the document measured 1703px tall at 1440x900, 1370 at 1280x720, 1218 at 1024x640, 1680 at 390x844, and 746 at 844x390. The rule now carries only `flex-direction` and `overflow` for the 150ms exit fade. `display: flex` moved to `dialog.modal[open]:has(.compose)`, beside the sheet and picker rules that already scope it to `[open]`.

The rest of the page height was a chain of hand-computed `calc(100dvh - var(--bar) - env(safe-area-inset-top))` values on `main`, `.card` and `.empty`. Each one only added up while nothing else rendered and the header was exactly `--bar` tall. `html` and `body` now clip. `body` is a `100dvh` flex column. `main` takes the leftover height with `min-height: 0`, and `.card` fills `main`. `.card-scroll` is the one scroller at every size. Phones lost their page scroll with it. Their `.card` and `.empty` use `min-height: 100%`, `.card-scroll` no longer sets `overflow: visible`, and the dock is an ordinary flex child at the card's bottom. The sideways phone block's fixed `height: 100%` pair became `min-height: 100%`. `.empty` gained `overflow-y: auto` for an empty or offline frame taller than a short window. Sticky `.top`, its `bar-rule` scroll animation and the `@keyframes` behind it are gone, because nothing scrolls under the bar any more.

`ui/app.js` lost `scroller()`, which returned `document.scrollingElement` whenever `.card-scroll` did not scroll. `snapshot()` and `restore()` read `.card-scroll` directly. `tests/ui-checks.js` gained the `page` scenario, which asserts that the document fits the window, that no closed dialog takes room, that the card or empty frame ends inside the window. It also checks that a long card body scrolls while `scrollTop` on the page stays 0. `mobile-card` now expects `overflow-y: auto` on the body and a still page. The README's web inbox paragraph says the page never scrolls and the card body scrolls between the card head and the dock.

On the old live build at 1440x900 the new check failed with `the page does not scroll (1425x1703 in 1440x900)`. A scratch daemon at 127.0.0.1:7393 ran the new binary with a failing tmux stub and two finding cards. `page` passed at 1440x900, 1024x640, 390x844 and 844x390 on the long card, on a short card, and on the empty inbox. At 390x844, `header`, `mobile-card` and `long-title` passed. A short phone card ended at 844, the screen bottom. The session sheet opened as `[true, 'flex', 'auto']`, faded with display `flex` while opacity fell from 0.85 to 0.03, and closed to `['none', 0]`. The document stayed inside the window through it.

The full gate passed on a clean worktree of the commit. It ran 384 Rust unit tests, the five integration binaries, 136 Node tests, both `node --check` runs, and `tests/smoke.sh`. The Emacs gate passed 75 ERT tests with checkdoc, and `cargo clippy --release` kept its existing 36 warnings. Commit `f80d88d` is on `origin/master`. The deployed `~/.local/bin/triage` matches `target/release/triage` at SHA-256 9f9c667d9da318dc6e7d1b40693dd5d0fb4852f51b503b09fbc0ba64bbe0ba92, `triage.service` is active and the queue answers 200. The served `style.css` carries `dialog.modal[open]:has(.compose)` and no `100dvh - var(--bar)` value. Live, the inbox passed `page` at 1440x900 and at 390x844 with touch after the deploy.

## Later defers one hour on a single press (2026-11-22)

Nick wrote, "change triage later button to always delay be 1 hour and no option. trigger on button. both emacs and webpage."

Later now defers the shown card for 60 minutes in both clients. The web inbox's Later button and its `l` key post `{"minutes": 60}` and the status line reads `Later 1 hour · <title>`. Emacs `triage-inbox-later` posts the same body and asks nothing. The daemon route did not change. `later_until` in `src/server.rs` still defaults `minutes` to 60 for any other caller.

The web inbox no longer holds a Later menu. `ui/app.js` lost `S.laterOpen`, `laterChoices`, `toggleLater`, `closeLater`, `menuKey`, the dock's `attrs` parameter with its menu, and the menu branches in the document listeners. `ui/style.css` lost the `.later` rule and every `.menu` rule, plus the phone anchor `position: relative` and the `:not([role='menuitem'])` selector. `ui/index.html` now tells the user the card comes back in 1 hour.

Emacs lost the same prompt. `triage-card-later-choices` went with it, `triage-card-result-message` takes three arguments, and `triage-queue-act` with `triage-inbox--act` no longer thread a CHOICE argument. `triage-card-choice-keys` stays, because the engine, model, and task pickers use it.

`tests/card-actions.test.js` asserts that `press(finding, 'l')` gives `['later finding 60']`, which fails on the old code. ERT `triage-inbox-test-later-defers-an-hour-without-asking` makes `read-multiple-choice` signal and checks the posted body. `tests/later-menu-focus.test.js` and the two Tomorrow ERT tests went too. The Later key case left `tests/emacs-keys.test.js`, and the menu block left `tests/ui-checks.js`, which would otherwise defer the card its next check uses.

The gate passed on the committed tree. It ran 384 Rust unit tests and every integration suite, 136 Node tests, both `node --check` runs, `tests/smoke.sh`, `make -C emacs check` with 75 ERT tests and checkdoc, and `cargo clippy --release` with the same 36 warnings. The gate also caught `tests/jump_preflight.rs` failing about one run in four on `Resource temporarily unavailable`, when the first request after a cold start refused the connection or outran the one-second read. The helper now retries a transient failure, as `tests/cli.rs` already does. Fifteen runs of that binary and four full runs then passed.

Commit `27bdad6` carries the change and `044ee2b` the test fix, both on `origin/master`. The deployed `~/.local/bin/triage` matches `target/release/triage` at SHA-256 be16bb34b15b0c16dda85cfcc3c3ed26115895384da74bdbc0ae4026f73ade17, `triage.service` is active, and `curl /app.js` matches `ui/app.js`. `triage-reload` in the Emacs daemon returned `(3 . 3)` from `triage-card-result-message`.

Chrome proved the press on a scratch daemon at 127.0.0.1:7393 with a tmux stub, never on the live cards. At a desktop dock the Later button had no `aria-haspopup` or `aria-expanded` attribute. Pressing it took the card away, left the DOM without `#later-menu`, dropped the queue from 2 to 1 and announced `Later 1 hour · Later click check`. At 600x600 the dock showed Later as an ordinary grid button, and `l` took the queue to 0 with `Later 1 hour · Later key check`. The stored events held two `later` records, at 3599997 ms, and 3599992 ms.

## Final reports end with the full summary (2026-11-22)

Nick's request: "Update both of my OMP and DSH config the part that prints the STAR format summary. Currently it just prints the short summary which is hard for human to read. What I think you should do is you should attach the current STAR format summary at the beginning of the original summary printed by the harness. Just attach it to the beginning so that I can read both."

Both engines take the report format from one place. `REPORT_STEP` in `src/cards.rs` goes into every omp and dsh brief. `report_request` copies the same text into `report-format.md` for sessions started outside triage. The omp and dsh configuration carries no STAR text of its own. Triage is the one place to change.

`REPORT_STEP` keeps the caveman STAR lines, the `Remaining:` lines and the `Recommended action:` line. After a blank line, the reply now ends with the summary the session would write without the report format, including how it checked the work. The summary must keep clear of the STAR, `Remaining` and `Recommended action` labels, because `omp::remaining_items` and `omp::recommended_action` read those labels anywhere in the reply. The parser stays as it was. `recommended_action` already ends the step at the first blank line. The summary stays in the card body and leaves the card status alone. The one-line report request now asks for nothing ahead of the report instead of the report alone, which could have read as a ban on the summary.

`a_star_report_followed_by_its_summary_keeps_both_on_a_complete_card` covers the card. The full gate passed on the committed tree: 384 Rust unit tests, 139 Node tests, `tests/smoke.sh` and 76 ERT tests, with the same 36 clippy warnings the tree carried before the change. Commit 970f6d041a796d861729a0c34aa54bd0a45c8adb is on `origin/master`. The deployed `~/.local/bin/triage` matches `target/release/triage` at SHA-256 a63e1d70dd14c41a08e5de5d4f8b7fc96fbeb11cf8e8a007d7c5962fa728c331, `triage.service` is active and the queue answers 200. The omp probe card `done:%307:81f13601` read `complete`, titled `Done: File holds hello, confirmed by read.`, with its pane showing the `ENVOY_STATUS` line, the STAR lines, `Remaining: none`, `Recommended action: none` and then the summary. The dsh probe card `done:dsh:session-663654e6-9c6c-494d-bb79-80c1b4a1ee2c:159` read `complete`, titled `Done: A 6-byte file holds hello and a newline.`, with its summary after `Remaining: none`. The inbox skipped both probe cards at 07:46 from outside this session. The omp body was read live from the queue and its pane before that, and the dsh body from the stored card record. The skill commit c502023563e8953fb384e03234fc5f1f5de21ccb is on `origin/main`.

## dsh Plan into runs without review (2026-11-21)

Nick's request: "for dsh plan mode i want both plan into and plan mode. plan mode does triage card approve as does right not, but pllan into should just execute wihtout asking me." Both dsh plan modes keep the omp planner on Opus 5.5 at xhigh, because a dsh session starts only in goal mode. The planner's pane carries `@triage_dsh_into` with `[model, effort, auto]`, which names the dsh model and effort the sheet chose and whether the plan runs without review. Plan keeps the reviewed card. Approve hands the plan file to a dsh goal session and closes the planner.

For Plan into, `approve_plans_into_dsh` approves the planner's card from the poll, after the poll releases the tracker lock, through the same `answer` call the inbox's Approve button makes. That card goes straight to History as `launched dsh:<sid>`. A failed hand-off rewrites `auto` to false and leaves the card queued for a manual Approve. Later polls then leave it alone. `omp_start` keeps every dsh planner in omp plan mode, because `--plan-yolo` would carry the plan out in omp. `PLAN_INTO_STEP` tells every Plan into planner to take the recommended default instead of asking. Both sheets show Plan and Plan into on dsh again, each with its own help line.

The full gate caught one older test that asserted a Plan into brief ends with the plan report step alone, which now also carries `PLAN_INTO_STEP`. It asserts the whole handoff. The browser check's card half assumed an omp card. It now expects the omp execution fields only when the focused card is omp. It also waits for the engine's model list before the executor default updates.

Commit `c8d6d91` is on `origin/master`. The gate on a clean worktree of the tip passed 383 Rust unit tests and every integration suite, plus 139 Node tests and `tests/smoke.sh`. `make -C emacs check` passed 76 ERT tests with checkdoc, and `cargo clippy --release` showed its existing 36 warnings. Live on the deployed binary, a dsh Plan launch opened `%285` with tag `[null,null,false]` and a start command holding `omp --config` and running without `--plan-yolo`. A dsh Plan into launch opened `%286` with tag `[null,null,true]`. Its card `plan:%286:toolu_bdrk_012SY5k5AeYbHkdGouBjEQoV` reached History as `done` with `launched dsh:session-61251585-bb1d-41d1-a9fb-2888c6869332`. That pane closed and `/tmp/dsh-plan-into-smoke/notes.txt` holds `plan into smoke`. Chrome passed `checkTriage('plan-into')` at 1280x900 and at 390x844 with touch. `triage-reload` in the Emacs daemon printed the new Plan into help line.

## Emacs delegation climbed the same Org ancestors forever (2026-11-21)

`C-c C-x S` on a heading under master.org's datetree froze Emacs and opened no sheet. `C-g` was the only way out. The live Messages buffer showed the command saving the file and then quitting without a message. The live buffer list had no `*triage dispatch context*` buffer, so the freeze happened during context capture before the sheet opened.

A fresh Emacs reproduced it at the "Share an ETA for the Navora changes" heading. `debug-on-quit` on `C-g` pointed at `triage-context--org-ancestors` calling `org-end-of-subtree`. An advice on that function logged the same day heading 60 times. The day heading holds child tasks and no body of its own. `triage-context--org-own-body` ran `org-end-of-meta-data`, which left point on the first child heading. The next `org-up-heading-safe` returned the day heading again. The walk never climbed out. A heading with no ancestors, such as the top-level `/tmp` test heading, never entered the loop, which is why it worked.

The body reader now runs inside `save-excursion`. The walk also stops if a step does not move point. `triage-context-test-org-ancestors-climb-every-level` covers a year, month and day chain and returns each title once. It hangs on the old code and passes with the fix. `triage-context-test-own-body-keeps-point` fails on the old code. The live daemon loaded the fixed file and captured the three ancestors of the Navora heading in milliseconds. The debug Emacs opened the Dispatch sheet for that heading with `dsh` and its attachment directory.

Files changed are `emacs/triage-context.el`, `emacs/test/triage-context-test.el` and `README.md`. Commit `641427a` is pushed to `origin/master`.

The full gate passed on the final tree: 383 Rust unit tests and every integration suite, 139 Node tests, both `node --check` runs, `tests/smoke.sh`, `make -C emacs check` with 76 ERT tests and checkdoc, and `cargo clippy --release` with its existing 36 warnings.

## The web inbox takes the Emacs client's keys (2026-11-21)

Nick has been updating the Emacs client and asked the web inbox to match its keys and features. Emacs is the reference and nothing in `emacs/` changed. The web keeps its own native forms where Emacs has none. Esc closes any dialog, Ctrl+Enter launches, Enter on a focused button presses it, and a picker stays a searchable list.

The two clients had drifted in the card dock, the session sheet, Later, Settings, refresh, and the Peek, History, and Context buffers. These keys moved.

| Where | Was | Now |
|---|---|---|
| Card: Dispatch | `i` | `d` |
| Card: Fix | `F` | `f` |
| Card: Do next step | `d` | `D` |
| Card: Acknowledge & close | `x` | `C` |
| Card: Copy reply | no key | `w`, on an info card with a body |
| Card: Execution model and effort | no key | `e` and `E` on an answerable plan card, `E` on dsh |
| Inbox refresh | `g` opened a new-goal sheet | `g` refreshes, and `c` still opens a new session |
| Settings | button only | `S` |
| Later choices | `1`, `2`, `3` | `1`, `4`, `t` |
| Session sheet options | `g p P` for Mode and `i F A V S` for Task | `m` and `T` into the group, then that button's key |
| Sheet start point | always in the text | a card opens on its options, a new session in its text |
| Launch | Ctrl+Enter, and plain Enter outside a button | Ctrl+Enter or Start; Enter alone never launches |
| New session text | cleared on reopen | kept until a session starts |
| Peek | `f` | `f`, `s`, `g`, `J`, `q` |
| History | buttons only | `t`, `r`, `g`, `q` |
| Context | none | `g`, `q` |
| Offline view | button only | `g` on Retry now |

Card keys follow `triage-card-actions` in the same order. The three new card actions carry no dock label, which keeps the dock free of new buttons. `g` refreshing the inbox moves the new-goal sheet to `c`, which the New session button already opens with the remembered mode and task.

The session sheet takes `triage-launch-options-map`. A card's sheet opens on its options and a new session opens in its text, as in Emacs. Plain Enter stopped launching, because Enter used to start a session from a sheet that now opens on its options. Outside a text field the sheet takes `m`, `T`, the seven picker keys, `a` and `D`. Tab moves from the options into the text and `q` closes the sheet. `choiceKeys` ports `triage-card-choice-keys`. Later and the Mode and Task segment hints then print the mnemonic their Emacs table would pick. A radio group shows its buttons' keys only while it holds focus, which keeps the row from carrying five hints at rest. Emacs pastes an image with `y`. The web pastes with Ctrl+V, which works anywhere in the sheet because the paste listener sits on the sheet. A `y` key would need `navigator.clipboard.read()`, which asks for a permission prompt.

The files changed are `ui/app.js`, `ui/index.html`, `ui/style.css`, `ui/sw.js` (shell v28), `README.md`, `tests/emacs-keys.test.js`, `tests/card-actions.test.js`, `tests/plan-mode.test.js`, `tests/session-sheet.test.js`, `tests/ui-checks.js`, `tests/custom-answer.test.js` and `src/cards/tests.rs`.

`tests/emacs-keys.test.js` is the guard against drift again. It loads the action table, `choiceKeys` and `SHEET_KEYS` out of `ui/app.js`, reads `triage-card-actions`, `triage-card-choice-keys` and `triage-launch-options-map`, and compares them. A key that changes in one client and not the other fails the Node suite.

Two Rust tests failed in a full parallel run at HEAD before this change. `dead_pane_whose_session_runs_elsewhere_makes_no_card` and `reused_pane_id_closes_old_pane_card_as_exited` both wrote a fake `/dev/pts/13` breadcrumb. Another test in the same run could hold that real pty, and its ctime then decided freshness for the tracker. The fake tmux script now names `/dev/pts/9013` and `/dev/pts/9042`, far above any pty the kernel hands out, the reused-id test gives its second pane `/dev/pts/9514`, and the mass-vanish test maps its second transcript to `/dev/pts/9013`. Both tests then passed repeated parallel runs.

The commits `35e4b6a4bc67d7202c16054e16e2c386fb6a3dd1` and `5e1d1a3d535002883061cd1854d2dbab30fc0ced` are pushed to `origin/master`. The gate on a clean worktree of the tip passed 378 Rust unit tests and every integration suite, 138 Node tests, `tests/smoke.sh`, `cargo clippy --release` with its existing 36 warnings, and `make -C emacs check` with 73 ERT tests and checkdoc. The main checkout, once the other session's dsh work was committed on top, passed the same gate at 383 Rust unit tests, 139 Node tests, 74 ERT tests and the same 36 clippy warnings. The binary was reinstalled to `~/.local/bin/triage`, `triage.service` restarted and reported active, `/v1/queue` answered 200, and `/sw.js` served `triage-shell-v28`.

Chrome passed `card-keys`, `session` and `header` at 1280x800 on a fine pointer, and `card-keys`, `session`, `header` and `portrait` at 390x844 with touch. The dock reported `Acknowledge & close` on `C` and `Dispatch` on `d`. A card sheet opened on its options with `d`. `T` moved into Task and showed `i f a v s`. The phone sheet showed no key hints. `q` closed the sheet from the options.

## dsh plan runs in an omp planner, and Approve starts a dsh goal session (2026-11-21)

Plan into on dsh is one plan mode. The planner is an omp plan window on Opus 5.5 at xhigh. Its tmux pane carries `@triage_dsh_into`, the dsh execution model and effort as JSON, `[null,null]` when none is picked. Refine sends the note to the planner and a new card supersedes the old one. Approve passes the plan file to a new dsh goal session, records `launched dsh:<sid>`, and closes the planner pane. dsh starts only in goal mode, so a dsh plan or next-step request on a running session returns `a dsh session starts in goal mode`.

The web sheet and the Emacs sheet show one plan mode for dsh. Its help line names the dsh session that carries the plan out. The Go bridge and the tracker's dsh plan-review handling are unchanged.

Two things changed for the installed omp 19.1.0. Its planner proposes through the bash tool, not `write xd://propose`. Its Plan Review shows `Refine plan` only once the review has comments.

Nick asked that the next omp update not break this, and not through a step he has to remember. A checklist script was written first and deleted, because it needed a person to run it. The code now carries the resistance. `omp::proposes` takes any object in a tool result that names a `planFilePath`, wherever it nests, so a new tool name or result shape still yields the proposal. The dsh approve path needs only that field and the review header. `refine_plan` closes the review with Escape when no Refine row exists, waits for the overlay to close, and types the note only then, so a changed footer fails with an error and sends nothing else. An omp pane that settles with no readable proposal is watched for 10 ticks. If a plan review is on screen at the end, the inbox gets a "Triage could not read the plan review in this pane" card that names the newest plan file, and the review stays answerable in its pane. A proposal that parsed but never became a card raises the same card. `omp::looks_like_plan_review` is the looser detector behind it: a boxed header naming a plan review, or a boxed row that starts an approval choice.

Live check on `/tmp/plan-into-smoke`: the planner opened on Opus 5.5 xhigh with its tag set. A plan card with `engine: dsh` appeared. Refine with the note produced a revised plan that writes both lines, and a newer card replaced the old one. Approve closed the planner pane and started dsh session `session-05770310`, which reported complete. `notes.txt` holds `plan-into smoke` and `refined`. Chrome on desktop and a 390x844 phone passed the `plan-into` scenario of `tests/ui-checks.js`, and `plan-approval` passed on a live dsh plan card.

A card was skipped at 09:56:15 through `POST /v1/cards/{id}/skip`, which records no caller. My gate cannot reach the live daemon: smoke uses port 7391, the ERT daemon tests bind their own port, and `priority_validation` uses port 0. The inbox tab already open in Chrome is the likely source. [INFERENCE: not confirmed.] Restore only works on queued cards, so a second planner proposal recreated the card.

`reused_pane_id_closes_old_pane_card_as_exited` failed in every full run once pty 10 and 13 were free on this machine. Its first pane takes a real kernel pty, which then collided with the second pane's fake `/dev/pts/13` breadcrumb. The second pane now uses `/dev/pts/9013`.

Verification: `cargo test --release` passed 382 unit tests and every integration suite. The new tests are `parses_bash_propose_result_from_omp_19_1`, `finds_a_proposal_wherever_the_result_nests_it`, `a_renamed_review_still_looks_like_one_and_chat_does_not`, `tracker_reports_a_plan_review_it_cannot_turn_into_a_card` and three `plan_refine_*` cases. `make -C emacs check` passed 74 ERT tests with checkdoc. Node tests passed 135 of 135. Smoke and syntax checks passed. Clippy reported the existing 36 warnings.

## Saved phrases removed from Triage (2026-11-21)

Nick asked to remove saved phrases. The web and Emacs session sheets no longer offer phrase buttons or pickers, and Settings now edits only the dictation dictionary. `/v1/dictation` returns and accepts `{dictionary}`. `Db::open` drops the legacy `phrases` column while preserving the dictionary; the stored prompts are deleted during migration. The review copy at `/tmp/triage-saved-phrases.md` stays untouched.

The migration test verifies that an existing dictionary survives and the database has only `id` and `dictionary` columns. The server test covers dictionary-only GET and POST. Remaining verification and live deployment results will be recorded here after the project gates finish.

## Emacs launch sheets require C-c C-c and add body phrase picking (2026-11-21)

Nick asked for `RET` to stop launching sessions, `C-c C-c` to be the only launch key, and saved phrases to work in the text section. I removed the `RET` submit binding. It now runs normal `newline` in the body and signals the read-only error on option rows. `C-c C-c` submits from both areas. The saved phrases now use ten complete prompts reviewed in `local://triage-saved-phrases.md`; the daemon dictionary stayed unchanged.

ERT covers both launch zones and normal `RET`. `make -C emacs check` passed all 74 tests and checkdoc. `cargo test --release` passed 386 tests. Node syntax checks and 134 Node tests passed. `tests/smoke.sh` passed. `cargo clippy --release` reported the existing 36 warnings. The live Emacs reload showed `RET` bound to `newline` and `C-c C-c` bound to `triage-launch-submit`. The dictionary remains empty and the daemon stores all ten phrases.

## Triage reload refreshes keymaps and the review clock waits a minute (2026-11-21)

`triage-launch-options-map` lacked `T` in the live Emacs daemon because loading a file does not reset a bound `defvar-keymap`. The new Task row appeared while its old keymap stayed in the sheet's text property. The five-second review-clock poll also closed review as soon as focus left a review buffer, splitting the review and interrupted task logbooks during normal screen changes.

`triage-reload` reloads Triage modules and copies refreshed keymaps into their existing objects, so text properties and buffers keep working. README now gives the compile-and-reload steps. The review clock keeps running across `*triage*` screens and brief visits elsewhere. It stops after 60 seconds away at the last seen time, then resumes the interrupted task there. The five-minute idle stop remains. Tests cover the live keymap object, clock grace, Triage screen changes, focus and start rules.

The Emacs compile, all 73 ERT tests and checkdoc passed. The full gate passed 377 Rust tests, 134 Node tests, the JavaScript checks, smoke test and build; clippy reported its existing 36 warnings. A scratch terminal Emacs reproduced the missing Task key, then showed the Task prompt after `triage-reload`. Commit `4e2d45da48e7287d0231003deceaf1b6f14c3442` is pushed to `origin/master`. The live daemon now maps `T` to `triage-launch-set-task`, has the 60-second grace clock and active timer, and shows no clock error. The working tree is clean; `worklog.md` is ignored by Git.

## Session sheet splits Mode and Task (2026-11-20)

Nick: "these are actually not all modes. i want these three modes. Goal Plan Plan into. and then these are more like \"what to do\" and maybe you should add more sensible ones. the only thing that these options should change is the additional user prompt injected."

The sheet mixed session start mode with task direction. I split them into Goal, Plan and Plan into modes, plus Investigate, Fix, Act, Verify, and Simplify tasks. Tasks now affect only the direction text added to a brief. Fix keeps the requested root-cause rule. Verify and Simplify cover common follow-up work. Defaults preserve each route's earlier behavior. Old mode values return 400 `unknown mode`. Unknown tasks return 400 `unknown task`.

Rust launch and brief handling, the web and Emacs clients, tests, README, and the triage skill changed. The responsive fix keeps the form within the dialog and lets short viewports scroll to Start.

The scratch API rejected old modes and unknown tasks. It wrote the Investigate brief and Verify session brief. The live service is active and serves `compose-task-verify`. An unknown task returns 400. The Emacs daemon reports the Verify task row. Desktop and mobile Lighthouse audits scored 100 across all categories. Browser checks passed Session, Plan into, and card keys on both viewports. The standalone picker regression suite passes. Its browser check timed out on a beta search.

The full gate passed 386 Rust tests, 134 Node tests, and 68 ERT tests with checkdoc. The smoke script and syntax checks passed. Clippy reported 36 warnings, matching the baseline. Commits `1f4f0229e0de22cb668fc9c7677aac9feb6431d6` and `c1b08cc2d3af0b9fe8f3a2a9b5d779ed5a6b500e` are on triage `master`. Chezmoi commit `aa7cc2a2fc09895009148f463733510e33494d4a` carries the triage skill update on `main`.

## One session sheet replaces New session and Dispatch (2026-11-20)

Nick: "also, i think you should just merge triage new session window with triage dispatch window and combine the possible options? merge and consolidate"

The inbox had two launch sheets with the same Engine, Model, Thinking, Execution model and image controls. New session added a working directory and tmux session and offered Goal, Plan and Plan into. Dispatch added a card context and an Instruction and offered Investigate, Investigate + fix, Act, Plan and Plan into. Every field was wired twice, once per sheet.

There is one sheet now, titled Session. It holds an optional context strip with the card's title, its source and a Clear button, one text area whose label reads Instruction for a card and What should the session do? otherwise, the dictation and image controls, the working directory and tmux session pickers, Engine, Model and Thinking, one Mode control with all six modes, and the execution model and effort for Plan into. A card hides Goal and the two directory pickers, and a finding's answers hide the two Investigate modes. Clear drops the card and leaves a plain new session. The New session button, a finding option, the card's Dispatch control, Plan next step, Do next step, Request final report and a finding's questions all open that one sheet, and each keeps the payload it sent before.

A plain session can now start on Investigate, Investigate + fix or Act. It posts `/v1/sessions` with the text as `prompt` and an empty `note`, which the daemon reads as a context Dispatch, so the typed text becomes the context and the mode supplies the direction and the report. That path arrived with the Emacs context work in `11088fa`, which this branch builds on.

The `#dispatch` dialog, its picker ids and its style rules are gone, and `tests/dispatch-sheet.test.js` became `tests/session-sheet.test.js`. The browser checks' dispatch scenario is now `session`, and `plan-into`, `picker`, `models`, `header`, `card-keys`, `compose-stays`, `pwa` and `card-status` pass on the live build. `session` failed once when the sheet was already open before the check ran, then passed on a closed sheet.

A live `POST /v1/sessions` with `mode: act` and an empty note wrote `# Act: Say hello and stop.`, put the prompt under `## Context`, carried the default direction and ran on Opus 5.5 at `xhigh`. Model, Thinking and the plan model read `@opus` and `xhigh` in the sheet.

The gate passed 387 Rust tests across six suites, both JavaScript syntax checks, 134 Node tests, the debug build and smoke script, and 67 ERT tests with checkdoc. `cargo clippy --release --all-targets` reports the warnings the tree already had.

Commit `87c4d9a` is on GitHub `master` above `11088fa`. `target/release/triage` and `~/.local/bin/triage` share SHA-256 `4dbc61df7de745896c340a24d2ad1fab5748427e687780eac8368d60f9661c4a`, `triage.service` restarted with its existing ExecStart and `/v1/queue` answers 200.

Justified keeps: Nick's quoted request keeps its exact wording. Paths, ids and the sheet label keep their exact text.

## Launch sheets keep their options live and Emacs context opens Dispatch (2026-11-20)

Nick: "in traige dispatch and new session screen, i want options to be always on and i just press one key to update option instead of calling C-c C-o every time. i want to prioritize ease of use and speed. think how magit does it. i want easy use and fast and good. think hard."

During the work Nick added that launch and cancel must also take one key and that the sheets should give the easiest TUI. He then asked to "Fix the envoy trigger replacement. When launching triage session from another orgmode session or notmuch email context, it should launch into triage dispatch not new session."

The Dispatch and New session sheets hid their options behind a `C-c C-o` transient menu, so every change cost two keystrokes and a popup. The preamble of each sheet now carries `triage-launch-options-map` as a `keymap` text property, which makes the option rows the menu. On those rows one key changes an option (`m d s e M t x X a y D p`), `RET` launches, `q` cancels and `TAB` moves into the text. In the text, `C-c C-c` launches, `C-c C-k` cancels and `S-TAB` or `C-c C-o` returns to the rows. The transient menu, `triage-launch--active` and `triage-launch--in-sheet` are gone because the setters act on the sheet they run in. Dispatch and context sheets open on their options. New session opens in its prompt, because the prompt is what that sheet needs first. Rows a sheet cannot use stay hidden. Their keys answer with a `user-error`.

The live run found that a model catalog arriving after the sheet opened moved point from an empty prompt to the top of the buffer. Typed letters then ran option commands. `triage-launch--draw` now puts point, and the point of every window on the sheet, back in the zone it was in. Test `triage-launch-test-a-redraw-keeps-point-in-its-zone` covers it.

`triage-delegate` opened a New session sheet and asked for a direction in the minibuffer first. It now opens a Dispatch sheet of kind `context` titled with the context's first line. The sheet starts in Investigate + fix with that mode's default direction and takes the card Dispatch modes. The direction is the sheet's text, so the minibuffer prompt is gone. The launch posts `/v1/sessions` with the context as `prompt` and the direction as `note`. On the daemon, `cards::Subject::parse` reads a request with a `note` as a context Dispatch. `cards::dispatch_context` then writes a card-style brief with `## Context`, `## Direction from the user` and the mode's instructions, status contract and report. A request without `note` keeps the New session modes and brief, so the web UI is unchanged. Cancel hides a New session or context sheet and keeps its text. A different context asks before it replaces a typed direction.

A terminal Emacs at 100 by 32 against a scratch daemon with a failing tmux stub exercised the sheets. `triage-delegate` on an Org heading opened `Dispatch · Org: Rename the launch hint` in Investigate + fix with point on the rows. `m a` switched to Act and point stayed on the rows. `e o`, `TAB`, typed text, `S-TAB` and `RET` launched the session. The written brief read `# Act: Org: Rename the launch hint` with the heading under `## Context` and the typed text under the direction. A notmuch thread opened the same sheet after the replace prompt. New session opened in its prompt and kept typed text there after the catalog redraw. Plan into showed the `x` and `X` rows.

The first full gate failed once in `tests/jump_preflight.rs`, where `pane_routes_return_404_for_missing_panes_and_preserve_other_statuses` reported that its server never answered. The test file picked a port by binding `127.0.0.1:0`, released it and handed the number to `triage serve`. Another process could take that port first. The spawned server then failed to bind, or a probe reached another test's server. Twelve copies of the test binary running at once reproduced it once in 120 runs. `triage serve` now prints `triage: listening on ADDR` to stderr once it holds the port. The tests start it on port 0 and read that line for the address. Under the same stress the file then passed 240 of 240 runs. The final gate passed with 387 Rust tests across six suites, `node --check`, 130 Node tests, the smoke script, clippy at its 36 existing warnings and 67 ERT tests with byte-compile and checkdoc clean.

Commit `11088fac16ba03bef6cc29f6a8cad354ef3687ff` is on GitHub `master`. `triage.service` restarted with its original ExecStart, logged `triage: listening on 127.0.0.1:7340` and answers `/v1/queue` with 200. `target/release/triage` and `~/.local/bin/triage` share SHA-256 `f092d325d99e9ae24d7e071cc75094920840eb451e23af5ec68f2e45a97f8b07`. After `emacs.service` restarted, the daemon loaded `triage-launch-context` and `triage-delegate` from the repo's freshly compiled files. The skill's chezmoi commit `2ed2685` is on origin main. It carries only the `triage-delegate` paragraph, because another session's edit to the settings line in that file is still uncommitted.

Justified keeps: Nick's quotes keep their exact wording. Key names, paths and identifiers keep their exact text, so their Vale matches are structural. The README colon before the key list introduces an enumeration. The long README sentence it opens is that list, as is the long sentence naming the gate's checks. Vale findings on lines this entry did not touch predate it.

## The plan model runs Opus 5.5 at xhigh (2026-11-20)

Nick: "i also want my default model and plan model for tirage dispath to be opus xhigh 5.5"

The default model was already `@opus` at `xhigh` on the live unit. The plan model followed it only because `--plan` took the bare selector and omp gave that role the level its own definition carried. A scratch pane showed `--plan=@smol` entering plan mode on Luna at `medium` while the session ran `xhigh`, so the plan effort came from the role alone.

`launch_flags` now renders `--plan=<selector>:<level>`, so a dispatch names the plan effort itself. A selector that already carries a level keeps it, and a launch with no thinking level leaves the plan model untouched. `names_level` holds the check that `omp_execution_model` already used.

omp's `modelRoles.plan` was `amazon-bedrock/global.anthropic.claude-fable-5-1:max`. It now reads `bedrock-mantle-anthropic/anthropic.claude-opus-5-5:xhigh` in `~/.omp/agent/config.yml` and in the chezmoi source `private_dot_omp/private_agent/private_config.yml`. A plain `omp` pane, started without launch flags, now enters plan mode on Opus 5.5 at `xhigh`. A plan brief typed into a waiting pane keeps that pane's own plan role, which no launch flag reaches. That role now names Opus too.

Test `the_plan_model_takes_the_launch_thinking_level` covers the appended level, a selector that keeps its own level, and a launch with no level.

On the deployed binary, whose SHA-256 `205bffff000f9379aed450b6ad094451de13b060c0ff7eec9aa0b68c0f0906b4` matches `~/.local/bin/triage`, `POST /v1/sessions` with `mode: plan` started `omp --config plan-mode-4a1d0988.yml --model=@opus --plan=@opus:xhigh --thinking=xhigh`, the pane footer read `bedrock-mantle-anthropic/Opus 5.5 · ◕ xhigh · 🗺 Plan`, and `GET /v1/models` reports default `@opus` and thinking `xhigh`. A fresh `omp` pane in plan mode read the same model and level. `triage.service` restarted with its existing ExecStart and `/v1/queue` answers 200.

The gate passed 384 Rust tests across six suites, both JavaScript syntax checks, 130 Node tests, the debug build, `tests/smoke.sh`, and 61 ERT tests with checkdoc. `cargo clippy --release --all-targets` reports the warnings it reported before.

## Triage defaults to Opus at xhigh (2026-11-20)

Nick: "change omp traige default model to be opus and default thinking effrot to be xhigh"

The live unit used `@kimi` at `max`. The new `modelRoles.opus` points to `bedrock-mantle-anthropic/anthropic.claude-opus-5-5` in `~/.omp/agent/config.yml` and its chezmoi source `private_dot_omp/private_agent/private_config.yml`. `~/.config/systemd/user/triage.service` now launches `@opus` at `xhigh`. The triage skill source `dot_agents/skills/triage/SKILL.md` records the setting. The public `README.md` keeps neutral defaults.

`triage.service` restarted successfully. The model API reports default model `@opus` and default thinking `xhigh`. A live New session launch ran `omp --model=@opus --plan=@opus --thinking=xhigh`. Its footer named `bedrock-mantle-anthropic/Opus 5.5` and `xhigh`. The probe completed. Cleanup removed its pane and scratch files.

The full project gate passed 383 Rust tests across six suites, both JavaScript syntax checks, all Node tests, the debug build, the smoke test, and 61 ERT tests with checkdoc. `cargo clippy --release` completed. Chezmoi commit `932f8ecf48249de487d22db9f2efea893c1227f6` is on `origin/main`. Both managed targets are clean. Triage code and its binary stayed unchanged.

Justified keeps: Nick's quoted request and the `Nick:` label retain their exact wording. Inline paths and CLI flags keep their exact text, and their Vale matches are structural. The colon after `ExecStart` in the skill introduces configuration values and is structural. The heading-length suggestion targets the entry heading. Other Vale findings in the skill and worklog predate this entry.

## Context launch recovery and capture fixes (2026-11-20)

Nick reported that New session submit printed `Starting…`, the daemon rejected `mode` as a map, and Emacs showed `No other window to select`. The requested scope covered debugging and fixes across the new path.

The launch path allowed a nil or structured mode to reach `triage-api--encode`. That function serialized nil as `{}` and a mode alist as an object. `SessionRequest.mode` expects a string. `triage-new-session` and `triage-launch--submit-compose` now repair invalid state to `goal`. `triage-start-session` rejects a non-string mode before it opens a request.

Submit hides the sheet at once under a hidden name and reports the launch in the echo area, so the client never waits for the daemon. Success kills the hidden sheet and failure shows it again with its text and options. A contextual launch asks before replacing a different unsent draft and clears stale executor choices.

Org capture widens narrowed buffers and accepts an agenda marker without clamping its position. Direction input happens before widening, so the visible narrowing does not change during the prompt. Region capture saves first, uses the saved text, and reports absolute line numbers without counting an unselected line at column zero.

`emacs/test/triage-launch-test.el`, `emacs/test/triage-context-test.el`, and `emacs/test/triage-daemon-test.el` cover these cases. The three initial mode tests and seven later context tests all fail on commit `eab7734`. On that commit, the daemon path reproduces the reported 422. After the fix, the launch reaches the stubbed tmux failure instead. Two read-only reviews informed the fixes. The second review found no remaining correctness bugs.

The final gate passed 383 Rust tests across six suites, both JavaScript syntax checks, all Node tests, the debug build, the smoke test, and 61 ERT tests with checkdoc. `cargo clippy --release` completed with its existing 36 warnings before `cargo build --release` finished.

Commit `befb431567ae07a92950cd2448d2cad33a6a4693` is on `origin/master`. `emacs.service` restarted with the new Emacs client. Its live probe sent a nil sheet mode through the fixed submit path and produced JSON string `"goal"`. The probe also confirmed cancellation protection and a retry-ready sheet after a simulated daemon failure. `triage.service` remains active because its binary and routes did not change.

`README.md` documents draft preservation, exact region capture, launch retry behavior, and duplicate-submit protection.

Justified keeps: inline identifiers, JSON values, HTTP numbers, and Lisp `--` tokens retain their exact text. Their Vale flags are structural. Comment prefixes and declarations also produce structural matches because the code configuration has no Elisp comment tokenizer. Both Vale checks pass for the new README paragraph. A sentence-length suggestion remains on the entry heading's structure.

## Context delegation replaces Envoy in Emacs (2026-11-20)

Nick: "there is currently envoy usage in emacs. i think you can replace all of it with triage emacs binding right? keep the hotkeys the same but replace the rest of the usage with traige. think best about the best UX and CX. and then just get rid of envoy i don't think i need it anymore?"

Envoy owned the Org, agenda, notmuch, and Dired dispatch commands, their report collection, and the unsubscribe fallback. Triage already had the decision inbox and launch sheets, but it could not capture the Emacs context into a session. The old `use-package envoy` block also carried source-refresh hooks and provider-specific settings that the new path does not need.

`emacs/triage-context.el` adds `triage-delegate`, `triage-delegate-omp` and `triage-delegate-dsh`. The commands capture an Org subtree and its ancestor bodies, an agenda heading, a complete notmuch thread, marked Dired files, or an active file region. They open an editable New session sheet in the context directory. Org tasks name an existing attachment directory. A selected mail passage limits the task to that passage while the complete thread stays reference. With a prefix argument, the command opens the launch options.

`triage-new-session` accepts optional prompt, directory and engine arguments without changing its ordinary draft behavior. `triage-start-session` exposes the same `/v1/sessions` path for unattended callers. `triage-model-selectors` reads the daemon catalog for the unsubscribe model prompt. The compose submitter and the unsubscribe fallback share the session-start function.

The old keys stay in place. Org and Dired bind `C-c C-x A/P/C` to the daemon's engine, `O` to omp and `S` to dsh. Agenda keeps `P/C/O/S`, notmuch show keeps `O/S`, and `C-c x O` still delegates an Org heading to omp.

The change removes the whole Envoy block, its autoloads, refresh hooks and report collector from `~/.emacs`.

`my/notmuch--unsub-omp` now starts a tracked Triage session instead of creating its own tmux window. `tmux::new_window` sets `OMP_MCP_STARTUP_TIMEOUT_MS=0` for every new omp window, preserving the unsubscribe agent's MCP startup wait for all Triage launches. `src/tmux.rs` covers the new environment argument.

The full gate passed. `cargo test --release` passed 383 tests across six suites. Both JavaScript syntax checks and `node --test tests/*.test.js` passed. `cargo build` and `tests/smoke.sh` passed. `cargo clippy --release` completed with its existing 36 warnings. `make -C emacs check` compiled every source and test file, passed checkdoc and ran 52 ERT tests with 52 expected results. A scratch daemon accepted `triage-start-session`, returned pane `%42`, wrote the prompt into its brief and passed the MCP environment to the tmux stub.

`triage.service` is active and answers `/v1/queue` with HTTP 200. The deployed `~/.local/bin/triage` and `target/release/triage` share SHA-256 `786b8b85690d2a07678fe4e35262d1f5fc00afd206a9fc33eb7e9f9f86a07379`. `emacs.service` restarted successfully. Its probe returned nil for Envoy features and `my/envoy-directory`. Every Org, agenda, Dired, notmuch and clock-prefix key named the expected Triage command. A terminal Emacs check at 100 by 32 cells pressed `C-c C-x O` on a scratch Org file. The New session sheet showed the Org subtree, `/tmp/` as its directory and `omp` as its engine. `~/.emacs` passes `check-parens` and the chezmoi decrypt round-trip. A search reports zero Envoy matches in `~/.emacs`.

Triage commit `eab77342e10a23c0a0dcf54802b258838a0b27c5` is on `origin/master`. Chezmoi commits `bd7b21121bc72a7b383d970869c36f9be0346140` and `2313e0176f8bb778d928c8049bee22804c2fcab9` are on `origin/main`. `README.md` documents context delegation and the MCP startup wait.

Justified keeps: Nick's quoted request, inline identifiers and CLI flags, the `Nick:` label, and the technical term `agent` retain their exact text. Their Vale flags are structural. Vale's Elisp output flags package headers, `--` in Lisp identifiers, prompt strings and function declarations because the code configuration has no Elisp comment tokenizer. Those matches are structural too. The new README prose passes both Vale checks.

## Magit-style hotkeys and option select (2026-11-20)

Nick: "read magic comamnd style and update the hotkeys/option select in triage emacs client to match magic style to optimize for speed and ease of use"

Magit's own dispatch (`magit.el`) keys every command by the mnemonic of its shown description and resolves conflicts with a shifted pair, `d` Diff and `D` Diff (change), or a next-best letter, and its changelog records rebinding a key "to keep it mnemonic." The triage Emacs deck carried three keys that broke that rule, all inherited from the web inbox's table: `i` on the button labeled Dispatch, `F` on Investigate + fix, and `x` on Acknowledge & close.

`triage-card-actions` in `emacs/triage-card.el` now keys Dispatch `d`, Investigate + fix `f`, Do next step `D` and Acknowledge & close `C`, so the dispatch family reads as Magit's own pairs do: `d`/`D` Dispatch and Do next step, `f` fix unshifted, `C` Close beside `c` New session. The dock, the keymap and the `?` menu all read the same table. They moved together. The `?` menu rows in `emacs/triage-inbox.el` and the package commentary in `emacs/triage.el` carry the new keys too. The web inbox keeps its own table in `ui/app.js`, which this change does not touch.

Fixed launch choices used sequential digits, so picking an engine meant counting rows. `triage-launch--read-fixed` in `emacs/triage-launch.el` now gives every choice a mnemonic key through the new pure function `triage-card-choice-keys` in `emacs/triage-card.el`: the first letter of each word, downcase before upcase, earlier labels keeping their key, digits after the letters run out. Engine reads `(d Default, o omp, D dsh, ?)`, the Mode prompt reads `(i Investigate, I Investigate + fix, a Act, p Plan, P Plan into, ?)` and each mode's help text now reaches `?` inside the prompt, which the old digit path dropped. Later reads `(1 1 hour, 4 4 hours, t Tomorrow, ?)`, so the digits name the hours instead of counting rows. `triage-card-later-choices` dropped its Emacs-only `:key` plists, which nothing else read. The deck's `E` Execution effort prompt in `emacs/triage-inbox.el` had kept `completing-read`. It now shares the sheet's mnemonic reader, so both surfaces answer the same way. Model, Execution model, Working directory and tmux session keep completion, because they hold long or free-text catalogs.


Every prompt still takes one keystroke, the prompt shows each key, and `?` lists the choices with their descriptions, which is what Magit's dispatch menus do. The choice-key function carries the test `triage-card-test-choice-keys-are-mnemonic`, the Engine test asserts `(?d ?o ?D)`, and the dock-render test expects `C Acknowledge & close`.

The full gate passed. `make -C emacs check` compiled every source and test file, passed checkdoc and ran 48 ERT tests with 48 expected results, including the daemon-backed suite. `cargo test --release` passed 383 tests across six suites, both JavaScript syntax checks passed, `node --test tests/*.test.js` passed, `cargo build` and `tests/smoke.sh` passed, and `cargo clippy --release` finished with its existing warnings. A batch Emacs run confirmed the deck keymap binds `d` to `triage-inbox-dispatch`, `f` to `triage-inbox-fix`, `D` to `triage-inbox-do-next` and `C` to `triage-inbox-close`, with `1-9`, `RET`, `j` and `q` unchanged, and confirmed the Engine prompt offers `d`, `o` and `D` and returns the picked row's value.


## New session directions and faster Emacs switching (2026-11-20)

Nick: "can you put the following instruction also in new session prompts in triage. also, the current triage meacs interfact is good but switching options is too slow. how can it remain good easy to use but make switching options faster and easier? think hard."

`session_brief` in `src/cards.rs` now places `DEFAULT_INVESTIGATE_FIX_DIRECTION` between the prompt and the report contract. Every New session launch gets the Act direction and root-cause rule in every mode and engine. The existing constant keeps the wording aligned with Dispatch. `start_session_rejects_blank_prompt_and_launches_brief` failed before the change and passed afterward.

The Emacs deck rebuilt and fontified every Markdown section on each card switch. A local action also reset the deck to its first card, which forced more switching to reach the next card. Fixed launch choices used `completing-read`, which forced a completion prompt instead of one key. Model catalogs loaded through synchronous HTTP on the UI thread when a sheet drew or an option changed.

`triage-render-markdown` now reuses equal source text through a weak-value hash, which lets Emacs reclaim unused entries. `triage-inbox--apply` keeps the old index after a local action, so the next card takes the removed card's place. `triage-launch--read-fixed` gives fixed launch choices digit keys through `read-multiple-choice`. `triage-launch--with-catalog` loads model catalogs asynchronously, shares each pending request, and drops stale callbacks. Sheets prefetch their defaults and redraw when the catalog arrives. Plan execution pickers use the same path. Model and Working directory keep completion because they accept free text and long catalogs.

The full gate passed. `cargo test --release` passed 383 tests across six suites. Both JavaScript syntax checks and `node --test tests/*.test.js` passed. `cargo build` and `tests/smoke.sh` passed. `cargo clippy --release` completed with its existing 36 warnings. The Emacs check compiled every source and test file and passed checkdoc. Its 47 ERT tests passed.

The batch took 75.4 ms, down from 174.2 ms. It covered 40 switches among 20 brief bodies. Terminal Emacs at 100 by 32 cells showed `j` moving from card 1 to card 2 and `k` returning. `e` opened the launch option menu's Engine prompt, which read `Engine (1 Default, 2 omp, 3 dsh, ?)`. Pressing `2` selected `omp` without a completion prompt.

A delayed-catalog terminal check opened the sheet immediately and kept the model prompt closed until the reply. The reply then opened the model prompt and updated the defaults. The prefetch and model picker shared one request.

Commits `c84c704257300864a143800f9ef93a344d0572f5` and `07f0b118808ccd82b14fcd0a177a948b6798c654` are on `origin/master`. The deployed `~/.local/bin/triage` and `target/release/triage` share SHA-256 `c1a271bd73fb766b33ba20630195f396e0fb7428bd1312d87900c60015ad750d`. `triage.service` restarted with its original ExecStart, is active, and answers `/v1/queue` with HTTP 200. A scratch daemon running the deployed binary launched through `/v1/sessions` with a tmux stub, and its brief contained both directions. The running Emacs loaded the new `triage-render.elc`, `triage-launch.elc`, and `triage-inbox.elc`. Its cache is live, the fixed Engine reader returned `omp`, and the async catalog probe returned `(t nil t)`.

Justified keeps: Nick's quoted request, inline Lisp identifiers and CLI flags, and the literal Engine prompt retain their exact text. Their Vale flags and the question-mark suggestion are structural.

## The test gate is part of the work (2026-11-18)

Nick: "fix this shit. see remaining: full test gate??? wtf??? test gate should always be part of the work. why is it remaining? why isn't it just finishing the whole thing??? fix it for all think generically think ponytail fix the root cause not just htis one session"

The report he quoted came from omp session `01a1ef8a-2d82-7744-a379-f088f91d0e37` in pane `%99`, which grouped sent-promise headings in autorules. That session ran `./deploy/verify-static.sh` under a 2400-second `timeout`. omp killed the gate at that deadline in its unit tests. The session then reported `agent-done` with "Remaining: Full test gate must finish before the task is complete." `ENVOY_STATUS_CONTRACT` allowed that report, because its `agent-done` bullet listed "full test gate" among the steps a report may leave open. Every brief and `report-format.md` carry that constant. Nearly three in ten of the `agent-done` and step-open cards since 18 October name an unfinished suite or gate.

Nick's follow-up "run full test suite?" started the gate again in that pane with `timeout: 0`. About a minute later, an Acknowledge & close on a reloaded copy of the pane's report card killed pane `%99` and the run with it.

`ENVOY_STATUS_CONTRACT` now calls a command that timed out or failed unfinished work. A new bullet makes the full test gate part of the work, which a report never hands back. It has the session fix every failure, including one its change did not cause. A run cut short starts again with a longer limit or none. The `agent-done` bullet now covers only a blocked step, such as a push or deploy the session cannot make or an approval Nick owns. README line 10 says the same. The omp rule `finish-the-test-gate` from chezmoi commit `8ff2e263e6d4cb5256a0e187f5d9c2479a6bcdd3` interrupts a report that leaves a gate open. Nick approved the global-instructions edit after the report, but the instruction guard still blocked the editor call, so that file remains unchanged.

`briefs_require_the_whole_outcome_and_keep_recommendations_exceptional` failed against the `3ba207a` contract at the first new assertion and passes with the change. The triage full gate passed: `cargo test --release`, both `node --check` runs, `node --test`, `cargo build`, `tests/smoke.sh`, `cargo clippy --release` and `make -C emacs check` all passed. Commit `5e3145d182a5c7a125ca628bd4c2d143ac1e3c8a` is on `origin/master`. The deployed `~/.local/bin/triage` has SHA-256 `85d6f3b480129d3eb1546f4dab5b9de064adfc8321e93ba793a332bc92352aed`. `triage.service` is active. The autorules static gate at `2a4d582` exited 0 and its sandboxed rule checks printed `all checks passed`. The runner removed its log before printing the summary, so the full gate's test count is unavailable. Autorules commit `712625f` records this result in its worklog.

## Report requests are one line and stop after the report (2026-11-17)

Nick: "The current way of enforcing STAR remaining format in OMPNDSH is effective, but it's not easy to read. It is too dense in one giant block and also hijack the OMP session in it every time I type something manually I think of the best way to do the same without being so invasive and the more human breathable human readable"

The session at `~/.omp/agent/sessions/-tmp/2026-11-16T18-10-03-722Z_01a1e58d-474a-75e4-a0c9-098655dde38c.jsonl` shows both complaints. Nick started it by hand with "set up tui/cli for dsh make sure it fully works". Triage asked for the report when the work ended, which got the STAR report he calls effective. He then typed follow-up questions. Triage typed the request again after four of the answers, at 18:35, 18:45, 19:08 and 21:27 UTC. Each request was `REQUEST_REPORT_TEXT`, one paragraph of about 1,700 characters. `reply_turn` marked every reply without a status line `no-final-report`. `chase_missing_reports` then asked each such card once its session's ten-minute window had passed.

The request is now one line. It tells the session to finish any open part of the task and to reply with the report alone. It names the `ENVOY_STATUS` line as the first line and `report-format.md` beside the database as the format. `report_request` in `src/cards.rs` writes that file from `REPORT_FORMAT_INTRO`, `ENVOY_STATUS_CONTRACT` and `REPORT_STEP` and rewrites it only when the text differs. That gives the briefs and the file one source.

The contract in each brief keeps every rule and now reads as a `## Final report` section. It has short paragraphs, the four STAR labels in a fenced block, and bullet lists under `Remaining:` and `Recommended action:`. `PLAN_REPORT_STEP` became a `## Plan handoff` section. The report step ends by saying that a later question gets a plain answer and that later work ends with a report in the same shape.

A session owes one report for each brief, or one in total when it started outside triage. `omp::turn_end` reads this from the transcript. `hands_over_brief`, which `dispatch_audit` shares, recognizes a brief or an approved plan. From that message on, the session owes a report until a reply whose `final_report` has a body. Because the dsh bridge lists no user messages, `report_card` in `src/cards/dsh_track.rs` asks the database. `Db::reported_since` looks for a report card of the session created after its latest launch swipe.

A reply without a status line from a session that owes nothing gets the new `CardStatus::Reply`. The web inbox and the Emacs client show "Reply" in the ordinary text color. `chase_missing_reports` skips the card. `report_due` stays true, which keeps `Request final report` on the card.

A session started outside triage still gets its first request. That request is the enforcement Nick calls effective, because the cited session's STAR report came from it.

Live probes found one defect in the first request line. It told the session to finish any open part of the task and then write the report. A dsh session answered with a sentence about open work ahead of the status line, which stopped the reply from counting as a report. The line now asks for the report alone and names the `ENVOY_STATUS` line as its first line. The same dsh session then replied with the report alone.

Tests. `a_reply_owes_a_report_until_one_follows_the_latest_brief` in `src/omp.rs` covers typed messages, briefs, approved plans and a status line with an empty report. `reported_since_counts_only_report_cards_of_that_session_after_the_bound` covers the query. In `src/cards/tests.rs`, `a_reply_from_a_session_that_owes_no_report_reads_reply` covers the status. `a_typed_question_after_the_report_is_not_asked_for_another` drives an omp pane through the fake tmux. `a_dsh_session_owes_one_report_for_each_brief` drives the fake bridge through a report, a typed question and a new brief. `launched_reply_without_status_line_offers_report_request` checks that the pane gets the one line and that the file holds the rules. `tests/card-content.test.js` and `emacs/test/triage-card-test.el` cover the label.

Gates. `cargo test --release` passed 383 tests. `node --test tests/*.test.js` passed 130. `node --check` passed on `ui/app.js` and `ui/sw.js`. `cargo build && tests/smoke.sh` exited 0. `cargo clippy --release` reports the existing 36 warnings. `make -C emacs check` passed 42 ERT tests.

Live proof. An omp pane in a scratch tmux session answered a typed prompt. Its card read `no-final-report` and the pane received the one line. The session's STAR report replaced that card as `complete`. A typed question then got a `reply` card. Triage left the pane alone for the next 50 seconds. A dsh session launched through `POST /v1/sessions` reported `complete`. A prompt sent through `/v1/dsh/{id}/send` got a `reply` card. The session showed no request 45 seconds later. `Request final report` on that card sent the line and the report came back `complete`. In Chrome the card head read "Reply" in the ordinary text color above the title at 1440x900 and at 390x844. The dock offered `Request final report` and the page stayed inside both widths. The Chrome check ran against a throwaway daemon on a copy of the database with tmux stubbed out, which left the live queue untouched. Both probe sessions are closed and the scratch directories are gone.

A Plan into launch in a scratch tmux session planned, approved its own plan and ended with a STAR report that read `complete`, which shows a plan still carries the report section.

Deploy. `triage.service` restarted at 21:25:59 PST with its original ExecStart. `target/release/triage` and `~/.local/bin/triage` share SHA-256 `3c58ca73948a738ea2a8430ead88f2715f30f9253dca4f58f34f90a2aaec6eb0`. `/sw.js` serves `triage-shell-v25` and the running Emacs reloaded `triage-card.el`. Commit `3ba207a767a1731f3b36e36dbbcd9f8ba9e968ec` is on GitHub `master`. The skill's chezmoi commit `20da232` is on origin main.

`README.md` describes the one-line request, `report-format.md`, what a session owes and the `Reply` status. The portable triage skill names the request line and the rule.

## Emacs inbox client (2026-11-17)

The Emacs package lives under `emacs/` and mirrors the web inbox through the daemon's HTTP API and event stream. It uses `plz`, `magit-section`, `transient` and the built-in `tabulated-list-mode`. `~/.emacs` binds `C-c I` to the inbox and enables the mode-line count. The ERT suite uses a scratch daemon, temporary database, private HOME and tmux stub. `make compile`, `make checkdoc` and all 38 ERT tests passed. `cargo test --release` passed 378 tests, and all 130 Node tests passed. Terminal Emacs checks confirmed card rendering, navigation, help, Dispatch, Later, History and Context. A Magit post-command error in Context was fixed by giving every context view a root section; a scratch-daemon regression test exercises the hook. Commit `02298ad` is on `origin/master`. The unrelated live-inbox-card tests passed after rebuilding `target/debug/triage`.

The reading layout leaves `triage-side-margin` of the window width blank on each side, 0.2 by default. The margins shrink so the text keeps at least 60 columns and never go under 2, which leaves a 162-column text column on Nick's 270-column frame. Each card section opens with a heading followed by a muted rule across the text width. A bare rule sets the key row apart at the bottom. Section bodies, options and the dock sit two spaces in from their headings. A blank line separates each block. `visual-line-mode` wraps long lines at words while `visual-wrap-prefix-mode` keeps their indent. The facts line and the dock break between whole items at the text width. The deck redraws when a resize changes that width. A header wider than the window drops the kind counts first, then the key hint, and the age last. Markdown headings in report bodies hide their # marks. An info body that opens with the card title as a heading drops that line, in the deck and in Context. The New session and Dispatch sheets use the same margins with a muted label column. History keeps the full window width for its columns. Its table uses `tabulated-list-mode` instead of `vtable`, because `vtable` truncates its half-character header padding on a text terminal. That rounding moved each heading one column further left of its data than the heading before it. `make check` passes 42 ERT tests, including tests for line breaking, margin sizes, hidden heading marks and the dropped title. Terminal Emacs under tmux confirmed the layout at 270, 140, 100, 60 and 40 columns, split side by side, and in Context and the New session sheet. The tabs seen in `tmux capture-pane` output came from Emacs cursor motion and were absent from the buffer.

## Final reports list open work separately (2026-11-16)

The final-report contracts asked omp and dsh sessions to put `R:` outcome and evidence on one line. A report could then put unpushed work, a future live test, and a guarded edit on three more `R:` lines. Triage read `Recommended action: none` as no open action and marked the card Complete. In the report for `done:%58:a7b7ac76`, eight `R:` lines mixed shipped results with work that remained.

`REPORT_STEP` and `REQUEST_REPORT_TEXT` now require each open action on its own `Remaining:` line after `R:`, with the action and its blocker, owner, or wait condition. They require `Remaining: none` when nothing remains. The `R:` line now covers finished work only. `Recommended action:` stays last. It may point to one item a session can carry out after Nick approves it, but not to an item only Nick can do or one waiting on a later event.

`omp::remaining_items` reads inline and paragraph-form Remaining labels. `recommended_action` stops before a Remaining label, even if that label comes after the recommendation. `reply_turn` keeps an agent-done or complete report marked Step left open whenever an open item remains. Investigations follow this rule too. A recommended fix without a Remaining item stays Complete.

Tests cover separate open items, `none`, bare labels, labels after the recommendation, report-card status for omp and dsh, investigation outcomes, and the request strings. `cargo test --release remaining` passed four tests. The final `cargo test --release` passed 378 tests. `node --check ui/app.js && node --check ui/sw.js` passed. `node --test tests/*.test.js` passed 130 tests. `cargo build && tests/smoke.sh` passed. `cargo clippy --release` reports the existing 36 warnings. Live omp and dsh probes each put a Nick-blocked file append on `Remaining:` and kept it off `R:`. Both cards were closed and the scratch directory was removed.

`README.md` and the portable triage skill describe the report format and card status. The skill source is `~/.local/share/chezmoi/dot_agents/skills/triage/SKILL.md`; its separate chezmoi commit `790580b` is on origin main. The triage binary and `~/.local/bin/triage` share SHA-256 `16e95a15a0832036f3065601e9b6a3e85acb70f1922b829578bb437d1547b492`. `triage.service` restarted with its original ExecStart, and `/v1/queue` returned HTTP 200.

## Ordinary reply cards now owe a final report (2026-11-15)

Nick asked why triage still had cards marked `No final report`. A DSH goal-closing reply had dropped its valid report, a status-only reply did not count as report-due, and the automatic chase stopped after one attempt even when the session refused a prompt as busy.

Live DSH session `session-13aee12c-dd82-43d0-88ea-cc39938f52f5` had a valid STAR report at seq 461, `update_goal` at seq 480, a plain closing reply at seq 488, and a completed turn at seq 490. Card `done:dsh:session-13aee12c-dd82-43d0-88ea-cc39938f52f5:490` was marked `no-final-report`. Card `done:dsh:session-59796df6-6d7b-4a1e-b9fe-611f2b381ba6:16` had body `Status received without a final report.` and `report_due: false`. These confirmed that the DSH selector discarded a prior-turn report and the shared reply path treated a status-only response as complete.

`src/cards/dsh_track.rs` carries a valid report from the immediately preceding completed DSH turn only for a goal-closing reply that calls `update_goal`; it rejects a carry across another closing turn. `src/cards.rs` marks every ordinary reply without a valid report due, including sessions without a triage launch trail. It still holds active goal rounds and exempts error and plan cards. The self-contained request names STAR and `Recommended action:`. A per-session probe cooldown retries definite busy refusals after 30 seconds, while an accepted or ambiguous request blocks another attempt for ten minutes. `src/omp.rs` redacts credentials in reply text before making titles; the regression suite exposed an AWS-key ordering bug in the shared redactor, which now checks AWS keys before long secret runs.

Regressions cover DSH goal carry and its bounds, the shared report parser, missing reports from OMP and DSH, active goal holds, status-only replies, busy retry, ambiguous refusal, and one request per session window. `cargo test --release` passes 372 tests; `node --test tests/*.test.js` passes 130 tests. Both JavaScript syntax checks and `cargo build && tests/smoke.sh` pass. `cargo clippy --release` completes with 36 warnings.

`README.md` describes the report policy and development gates. The triage skill now documents ordinary-card requests and retry limits. The regression suite also checks that report titles redact AWS credentials.

Commit `a4c5e7b735a83f33cddc4ac32bbd62fc07693ca9` is on GitHub `master`. `triage.service` restarted with its existing unit. `target/release/triage` and `~/.local/bin/triage` share SHA-256 `c22d0110232ee827b4b4be4496583a1c69f66ede505a2c21e955256790bbe226`. The live queue returned HTTP 200 with one complete report card and `report_due: false`.
## Next-step buttons continue a dsh card's session (2026-11-15)

Nick: "I think there is still a bug in triage where a dispatch action does not land in the same session in DSH think hard and  fix."

The swipe log held four exceptions to the 2026-11-12 same-session rule. Each was an Act on a dsh report card with an open recommended step: `session-0d4345e6` launched `session-a7fa76b8` at 2026-11-14 21:52:19 PST; `session-4af72107` launched `session-c683ee4f` at 21:55:39; `session-f8bba933` launched `session-3f572998` at 21:56:13; and `session-307aae37` launched `session-5e1f7367` at 2026-11-15 07:37:28. Each swipe said `Act` and recorded the new session as its launch target.

`ACTIONS.plan` and `ACTIONS.doNext` in `ui/app.js` set `newWindow: true`. `cards::dispatch` passed that flag to `dsh_track::launch_brief`, whose filter skipped the dsh session and started another one. dsh has no tmux windows. Its `/v1/prompt` route queues a goal brief in the session's next turn, while its `/v1/launch` route can relaunch a plan in the same idle session. The dsh-host journal shows the four extra sessions launched in goal mode without a prompt sent to their source sessions. Nick stopped the last one and pasted its prompt into the source session himself.

`dsh_track::launch_brief` now ignores `new_window`. A dsh goal brief prompts the card's session, including for Do next step. A plan or Plan into brief relaunches the same session when it is idle. A missing session or a refused prompt keeps the existing new-session fallback. Other state-read errors now return to the caller and leave the card queued, since the session may still exist. omp keeps its existing new-window behavior. The README, Dispatch comments, keyboard help and triage skill now state this split; `ui/sw.js` advances to `triage-shell-v24`.

Regression tests. `dsh_next_step_dispatch_continues_the_cards_session` covers a next-step Act prompt and next-step Plan relaunch, both sent with `new_window: true`, and asserts that both target the card's session. `dsh_dispatch_reports_a_failed_state_read_and_starts_no_session` proves a bridge state-read error returns unchanged and starts no extra session. Before the fix, the first test failed with zero prompts instead of one. The second unwrapped an `Ok(())` instead of the bridge error. After the fix, both pass; all 63 `dsh_` tests pass.
Tests and gates. Both new tests failed on the old implementation: the next-step test saw zero prompts, and the failed-state test got `Ok(())` instead of the error. With the fix, `cargo test --release` passes 365 tests, `cargo test --release -- dsh_` passes 63, `node --check` passes on `ui/app.js`, `ui/sw.js` and `tests/ui-checks.js`, `node --test tests/*.test.js` passes 130, `cargo build && tests/smoke.sh` passes, and `cargo clippy --release` reports no new warnings in the changed code. Existing clippy warnings remain in untouched code.

Live proof. After deployment, a dsh report's next-step Act sent a prompt to the session named by its card. Its history swipe named that same session, and the dsh-host journal showed the prompt on that session. The new key help reads `Do next step: run a report's recommended step as goal work`. Desktop at 1440x900 and mobile at 390x844 both fit the updated row without horizontal overflow.

Deploy. `triage.service` restarted at 11:07:30 PST with its original ExecStart. `~/.local/bin/triage` and `target/release/triage` share SHA-256 `4c717878f7dfaaf705c0138b1b61ad35ca6205edbc80bd5e44bf4008d13e916d`. The live `/sw.js` serves `triage-shell-v24`, and the live key help carries the updated text.

## Investigate + fix joins Investigate in the Dispatch sheet (2026-11-15)

Nick: "in triage i want two modes for investigate mode dispatch. i want an investigate + fix one where its basically act mode but with this defualt prompt" The sheet had one investigate mode, which changed nothing.

Investigate + fix is Act with its own default direction. It starts in goal mode, heads its brief `Action`, and carries `ACT_INSTRUCTION` and the `complete` / `agent-done` / `incomplete` contract. Its swipe reads `Investigate + fix`. Its default direction repeats the Act direction and adds: "Investigate and fix the root cause permanently and generically, not just this one problem. Make sure you don't break anything and that this type of problem does not occur again." The sheet opens the Instruction on that text. A launch that names no note carries it in the brief.

The sheet lists the mode under `F` and in the Mode row after Investigate. A finding option whose label starts with "Investigate" and names a fix opens the sheet in the new mode, while "Investigate first" stays read-only. A finding question still refuses both investigate modes, because its decisions carry their own Skip, Keep and read-only rules. The deferred reason for an ask or plan card stays `acting`. That keeps `pane_launch_since` and the trail finding the launch. The read-only rule reads the swipe text, which is not `Investigate`. The new mode owes no next step.

`DEFAULT_INVESTIGATE_FIX_DIRECTION` and `direction_of` in `src/cards.rs` supply the direction to all three brief builders. `ui/app.js` carries the same words and its `defaulted` flag keeps an untouched default out of the card note. The API accepts `investigate-fix`. `ui/sw.js` is `triage-shell-v23`.

Tests. `investigate_and_fix_takes_the_act_contract_and_its_own_direction` covers the brief shape, both defaults, a typed direction and the `ui/app.js` copy. `an_investigate_option_that_names_a_fix_takes_the_investigate_and_fix_mode` covers label inference. The dispatch integration test now asserts the fix brief and swipe. `tests/dispatch-sheet.test.js` covers the prefill, switching defaults and the mode Launch sends. `tests/card-actions.test.js` pins `F`. `tests/ui-checks.js` covers the default in the browser. All 355 Rust tests, the CLI, jump, priority, theme and ui-check suites, 130 Node tests, the JavaScript syntax checks and `tests/smoke.sh` passed. The write pass leaves only structural flags, which are the quoted prompt, the `swipe` term, the time colons and the required `Recommended action:` label.

Deploy. Commit `148439e` is on GitHub `master`. `triage.service` restarted at 07:59:52 PST with its original ExecStart. `~/.local/bin/triage` and the release build share SHA-256 `00c2c9ddd943768d0c174b86543089b4ad6bbbfa8723cdb81483ad71a6d320db`. The live `/app.js` carries the new mode and `/sw.js` serves `triage-shell-v23`. In Chrome at 1440x900 and at 390x844 the sheet showed five modes and Investigate + fix opened on its direction. The browser `dispatch`, `card-keys` and `plan-into` checks passed on a scratch daemon. The `dispatch` check also saw Act put back the shorter default.

Recommended action: none.

## An Act launch starts on a default direction (2026-11-14)

Nick: "add default text for triage act instruction box, something along the line of "do everything reasonably think hard,, think ponytail make smart efficient effective clean decisions" meaning if i don't type anything this is the default instruciton"

The Dispatch sheet's Instruction opened empty in every mode. An Act launch that left it empty went out with an empty direction. Act now opens the box on this direction. "Do everything reasonably and think hard. Think ponytail: the smallest change that fully solves the task, with smart, efficient, effective and clean decisions." Every Act brief that names no note carries the same words. A finding answer and a direct API dispatch then decide the same way as a launch from the sheet.

`DEFAULT_ACT_DIRECTION` and `direction_of` in `src/cards.rs` supply the direction to `dispatch_brief`, `finding_brief` and `finding_answers_brief`. Typing replaces it. A blank note counts as empty. Investigate, Plan and Plan into keep an empty direction. `ui/app.js` carries the same words for the box. The draft's `actDefault` marks an untouched default, cleared by another mode and replaced as soon as the user types. Launch leaves it out of the request, which records no note on the card. The daemon fills the brief with the default in its place.

Tests. `the_inbox_prefills_the_act_direction_every_act_brief_carries` covers the three brief builders, a blank note, a typed note, the other three modes and the copy in `ui/app.js`. `tests/dispatch-sheet.test.js` covers the prefill, its clearing for another mode and a typed instruction that survives the switch. Removing the Act arm of `direction_of` failed the Rust test. Removing the prefill failed both new Node tests. All 353 Rust tests, 129 Node tests, the JavaScript syntax checks, `cargo clippy` and `tests/smoke.sh` passed.

Deploy. Commits `716e653` and `483eb27` are on GitHub `master`. `triage.service` restarted at 22:22:10 PST with its original ExecStart. `~/.local/bin/triage` and the release build share SHA-256 `335b44dec2cd89309a62ddc6f069f23adc342ecb4a1f0bce4cde58545c378b54`. The live `/app.js` matches `ui/app.js` byte for byte. `/sw.js` serves `triage-shell-v22`. The queue names shell `W/"6d15b087ce959a9e"`, the same ETag `/app.js` carries. In Chrome at 1440x900 and at 390x844 the Act sheet showed the default. Plan cleared the box while Act put it back. A typed instruction survived the switch. The browser check acknowledged the queued report with a stray `a` key and put it back with `/v1/cards/{id}/reload`.

## Every card action works the same on every card (2026-11-14)

The audit crossed every card shape with every input. A shape is a kind, a harness, a session or its absence, a prompt the inbox can or cannot answer, questions, an open step, a missing final report or an ended run. The inputs are the keys, the dock, the option buttons, the Dispatch sheet and the HTTP routes. A throwaway harness in the inbox page pressed every key and every button on a scratch daemon's seeded cards with POSTs blocked. It listed what each input opened and what it would have sent.

What disagreed. The keys lived in `KEYS`, their handlers in `CARD_KEYS` and the buttons in a hand-written dock, each with guards of its own. `v` and `J` raised "This card has no tmux pane." on a finding, whose dock shows neither button. `J` on a dsh card raised "dsh sessions open in the dsh web UI." beside an Open button that worked. An ask answered in its pane drew Peek and Jump inside its notice, hid the Note field and ignored `n`. The Dispatch sheet kept the engine of the card before. One dsh card moved every later omp card and finding to dsh. The sheet held an instruction draft apart from the card's Note. Launch sent the mode the sheet opened with, even after the user picked another Mode. Finding options carried a `Do: ` prefix that ask and plan options never had. Later announced "Sent Custom answer" on an ask and "Acknowledged" on a report. Close announced "Closed pane" for a dsh session. The Execution effort field of a dsh plan card read `Planner effort`, `Role level` or `needs an execution model`, depending on which card's catalog the inbox read last. On the server, Dispatch from a plan card typed the brief into the pane that held the open Plan Review, where typed text runs as overlay keys. It then resolved the card while the review still waited for its answer.

The design now has one table. `ACTIONS` in `ui/app.js` lists every card action in dock order with its key, its label, the cards that offer it and what it runs. `dock`, the key handler and `primary` read it through `offers`, `actionOf`, `labelOf` and `leadOf`. A card that offers an action shows one button for it under one key, while a card that does not offer it ignores the key without a toast. The table replaced `KEYS`, `CARD_KEYS`, `planNext`, `acknowledge`, `closePane`, `requestReport`, `restoreRun`, `skip`, `paneButtons` and `fromCard`. `ui/app.js` came out about a hundred lines shorter.

Decisions. A prompt answered in its pane leads its dock with Peek for Enter and holds no buttons in its notice. A dsh card shows Open on the Jump key, where `J` opens the dsh web UI. Each card has one note, which the Dispatch Instruction reads and writes. Its field on the card shows line breaks as spaces. The sheet opens on the engine of the card's own session each time, which is dsh for a dsh card and omp for a card with a tmux pane. A card without a session keeps the engine last picked in the sheet. Launch sends the mode the sheet shows. `planExecutorView` sets the effort field's label and levels from the shown card's draft when it draws the card. `otherAllowed` owns the answerable check. `resultMessage` announces `Later <label>` and `Closed`. In `src/cards.rs`, `launch_brief` types a brief into a waiting source pane only for an info card. `dispatch` defers a plan card for an hour the way it defers an ask.

Dropped. Making `triage.info` honor `data.refs` looked like a gap between the README and the daemon. An info card's `refs` name the session transcript that supersede and restore read. An ingest event could then point a notice at a transcript. The README now lists `title`, `body` and `level` only.

Tests. `tests/card-actions.test.js` loads the real table and runs every card shape the daemon queues against every action. It checks the buttons each card shows, that a button and its key run the same action and that a key is silent on a card without the action. It also checks what Enter runs, the keys Dispatch advertises and the announced result on each kind. That file replaced `card-keys`, `ack-close-primary` and `next-step`. `tests/dispatch-sheet.test.js` covers the engine preselect, the shared note and the mode Launch sends. `plan_card_dispatch_opens_a_window_and_keeps_the_review_card` in `src/cards/tests.rs` fails without the `cards.rs` change. The effort-field test in `tests/plan-mode.test.js` fails without the `planExecutorView` change. `tests/ui-checks.js` gained the shared note in `dispatch` and Open on the Jump key in `dsh-card`.

Gates. `cargo test --release` passes 351 unit tests plus the CLI, jump-preflight, priority, theme and ui-check suites. `node --test tests/*.test.js` passes 128 with `TRIAGE_BIN` set to the release binary. `tests/smoke.sh` exits 0, as does `node --check` on `ui/app.js`, `ui/sw.js` and `tests/ui-checks.js`.

Live proof. The harness ran again on the final build and matched the first run after the change on every key and button. The one lasting difference was the `No final report` label that the status change brought. Two focus readings differed and did not repeat in a rerun. In Chrome at 1440x900 the `card-keys`, `card-status`, `dispatch`, `dsh-card`, `finding-other`, `plan-approval`, `plan-into` and `header` checks passed on reply, ask, plan, finding and dsh cards. At 390x844 `mobile-card` passed on every card with options. So did `card-keys`, `dispatch`, `dsh-card`, `card-status` and `header`. A dsh plan card read `needs an execution model` on a fresh load, on the second dsh plan card and after an omp plan card's picker had opened.

Deploy. Commit `62dd20e` is on GitHub `master`. `triage.service` restarted at 10:44:35 PST with its original ExecStart. `~/.local/bin/triage` and the release build share SHA-256 `8d4175668deee15951ccb1fcd22dffaba1e28cabebbaf65c17197149319adaa8`. The live `/app.js` matches `ui/app.js` byte for byte. `/sw.js` serves `triage-shell-v21` and the queue names shell `W/"14033aefab41f43f"`. The live inbox drew the table's dock on its queued cards at 1440x900 and at 390x844.

Recommended action: none.

## Every card states an outcome and asks for a missing one (2026-11-14)

Nick: "fix no status lline. each trgie card must have status line"

The card he pointed at carried a dispatched session's report with an unstated outcome. Its head read "No status line." That card was the one shape where he could not read an outcome from. It was also the one shape triage knew nothing about.

A reply whose first line is not a status line leaves the run without a final report. `reply_turn` records it as `no-final-report`, the state `Unreported:` and `Ended mid-turn:` cards already use. The head shows `No final report` in amber. `CardStatus::NoStatus` stays in `src/events.rs` so cards stored with it still parse. `ui/app.js` labels that stored value the same way. Nothing writes it now.

The label alone was not the fix he asked for. A session triage briefed owes a status line. `Tracker::chase_missing_reports` asks for it. It runs after each poll over the queued cards. Its target is a card younger than ten minutes whose report is due and whose outcome nobody stated. `REQUEST_REPORT_TEXT` goes into a waiting omp pane, or through the bridge to an idle dsh session. `Tracker.chased` then holds that session, which gives one session one ask per daemon run. The card stays queued. The report that answers the ask supersedes the card, which leaves the inbox holding a card with a stated outcome. `request_report` and the chase share `ask_for_report`, which refuses a busy pane or session and sends nothing.

`cardStatus` in `ui/app.js` now returns a line for every card. An outcome this build does not know falls back to the title prefix and then to the card's kind. A plan card reads `Plan ready`, an ask or finding reads `Waiting on you`. A producer reads `Notice`. The shell cache moved to `triage-shell-v20`.

Tests. `a_report_without_a_status_line_asks_its_session_once` drives the chase through the fake tmux harness. The card alone types nothing at all. One call sends the request to the pane. A second call leaves the pane untouched. The card stays queued for the answer. `every_reply_states_its_outcome_for_the_card_status` pins the new reading. `tests/card-content.test.js` gained a stored plan card and an unknown outcome. `tests/context-thread.test.js` and `tests/ui-checks.js` name the new label.

Gates. `cargo test --release` passes 350 unit tests plus the CLI, jump-preflight, priority, theme and ui-check suites. `node --test tests/*.test.js` passes 126. `node --check` passes on `ui/app.js` and `ui/sw.js`. `tests/smoke.sh` exits 0.

Live proof. In Chrome at 1440x900 the queued card read `Complete` in green above its title. The history rows read Complete, No final report, Step left open, Waiting on you and Incomplete. At 390x844 the line stayed visible above the title and the page stayed inside the phone width.

Deploy. `triage.service` restarted at 10:20:12 PST with its original ExecStart. `~/.local/bin/triage` and `target/release/triage` share SHA-256 `71a2d8414c0b8f905dc2ffd59020ecd6a37d5c408861a1d27a56a66dec8f5ed6`. The live `/app.js` matches `ui/app.js` byte for byte. `/sw.js` serves `triage-shell-v20`. The queue names shell `W/"c327171c1778e30b"`.

Recommended action: none.

## The Implement mode is gone (2026-11-14)

Nick: "fisnih this One thing for you: yesterday's unfinished removal of the Implement mode was sitting in src/cards.rs with the tree not compiling."

The parked change removed `Start::Implement` and `DispatchMode::Implement` and left every place that named them in place. The tree would not build. Finishing it meant following those names out of `cards.rs` into the dsh dispatcher, the brief builders, the UI, the README and the tests.

Plan approves a design before it runs. Act runs the work the card asks for. Together they cover what Implement did. The removal drops the fourth dispatch mode from `DispatchMode` and `Start`, the `IMPLEMENT_INSTRUCTION` paragraph, the `# Implement:` brief title, the `Implement the plan in the brief at <file>` dsh prompt, the dsh plan decision that an implement dispatch took on a plan-mode session, and the `I` shortcut with its dispatch segment in `ui/index.html`. `dsh::State.plan_active` had no reader left. It went too. A dispatch that names `implement` is now an unknown mode, which the route already refuses with 400; a plain finding answer that names it falls back to the option's own mode, as any unknown mode already did. The shell cache moved to `triage-shell-v19`.

`tests/ui-checks.js` also gains the `card-status` scenario the previous entry left open. It needs a card shown and checks the outcome line above the title: a known label, the color that label carries, a title without its status prefix, plus a page that does not scroll sideways. The README's scenario list names it and drops a duplicated `models` sentence.

Tests. The four implement tests are gone with the mode: the dsh plan-mode answer, the idle-session prompt, the implement brief and the implement launch. `dispatch_mode_parse_accepts_known_modes_only` now asserts that `implement` parses to nothing. The finding-question error text reads `act, plan, or plan-into`. `tests/card-keys.test.js` loses `implement: 'I'` from its pinned table and its dispatch-mode loop.

Gates. `cargo test --release` passes 349 unit tests plus the CLI, jump-preflight, priority and theme suites. `node --test tests/*.test.js` passes 126. `node --check` passes on `ui/app.js`, `ui/sw.js` and `tests/ui-checks.js`. `tests/smoke.sh` exits 0. Clippy reports the same older lints as before the change, none in the removed code.

Live proof. A scratch daemon on 127.0.0.1:7398 ran the deployed binary with a throwaway db and two ingested cards. `checkTriage('card-status')` passed on the finding card as "Waiting on you" and on info cards as "No status line" and "Complete", at 1440x900 and again at 390x844 with no assertions. The Dispatch sheet listed Investigate, Act, Plan and Plan into, with no Implement segment and no `#dispatch-mode-implement` node, on desktop and phone. A pressed `I` key opened no sheet. The keys sheet listed 25 rows with no `I` row. `checkTriage('card-keys')` passed on the same page. The scratch daemon, its tab and its db are gone.

Deploy. `triage.service` restarted at 09:11:55 PST with its original ExecStart. `~/.local/bin/triage` and `target/release/triage` share SHA-256 `7e27299f4088375a5e799eef93b451c8911fb7fcbed6fc0f8940e3e69359d66a`. The live `/app.js` and `/` match the committed files byte for byte, the queue names shell `W/"80655ed0451934ae"`, and `/sw.js` serves `triage-shell-v19`. Commit `1ba97de` is on GitHub `master`.

Recommended action: none.

## Every card states its outcome (2026-11-14)

Nick: "i want the complete or not status on all cards"

The card he was looking at was an agent reply with no `ENVOY_STATUS:` first line. A reply like that keeps a bare title. The head then showed nothing about the outcome. Six of his seven cards sat in that state or looked the same as a job result.

The outcome is now a field on the card instead of a title convention. `CardStatus` in `src/events.rs` holds the eight outcomes: `complete`, `step-open`, `incomplete`, `no-final-report`, `no-status`, `plan-ready`, `waiting` and `notice`. Every card construction sets one. omp and dsh replies take theirs from the same reading that writes the title prefix. A reply without a status line reads `no-status`. A status line with no report body reads `no-final-report`. A turn that stopped with an error reads `incomplete`. The ended-session cards (`Unreported:` and `Ended mid-turn:`) read `no-final-report`. Ask and finding cards read `waiting`. Plan cards read `plan-ready`. Cards a producer sends through `/v1/ingest`, launch-failure cards included, read `notice`.

`ui/app.js` draws that field as the same colored line above the title it already used for reports. It reads the title prefix only when the field is missing. A card stored before the field existed reads its outcome from the prefix. An info card with no transcript ref counts as a notice. An ask or finding card counts as waiting. That fallback is what put a status on the six cards already in Nick's inbox, because their stored JSON carries no field. History and context rows show the same label beside the kind, in the same colors, from a `.row-status` chip. The history route now carries `status` and `refs` for it.

The labels are the ones the base UI already used. "Complete" shows in green, "Step left open" in amber, "Incomplete" in red, "No final report" in amber. New are "No status line" in amber, plus "Plan ready", "Waiting on you" and "Notice" in the ordinary text color. The shell cache moved to `triage-shell-v18`.

Tests. `every_reply_states_its_outcome_for_the_card_status` pins the six reply outcomes plus the carried closing report. The dsh ask test asserts `waiting`, the dsh report test asserts `complete`, the dsh plan-mode test asserts `plan-ready`, and the omp plan card test asserts `plan-ready`. `tests/card-content.test.js` gains `every card states the status the daemon gives it`, and `tests/context-thread.test.js` gains `a context item states the card status beside its kind`. The three history harnesses learned about `rowStatus`, and the context harness now loads the real status helpers.

Gates. `cargo test --release` passes 353 unit tests plus the CLI, jump-preflight, priority and theme suites. `node --test tests/*.test.js` passes 126. `node --check` passes on `ui/app.js` and `ui/sw.js`. `tests/smoke.sh` exits 0. Clippy reports nothing new in the changed code, though the tree still carries its older lints.

Live proof. The deployed daemon serves shell `W/"182f4c01c35b8064"` for `/app.js`, the same bytes as `ui/app.js`, and `/sw.js` serves `triage-shell-v18`. In Chrome at 1440x900 the seven queued cards each carried a line. Three legacy `Done:` cards read "Complete" in green, the legacy `Incomplete:` card read "Incomplete" in red, and the two replies stored before the field read "No status line" in amber. A card written by the new binary carried `status: no-status` and read the same. At 390x844 the head held its layout with the line above the title and no horizontal overflow. The history sheet showed "No status line", "Complete" and "Waiting on you" on rows whose cards predate the field.

Deploy. `triage.service` restarted at 08:55:49 PST with its original ExecStart. `~/.local/bin/triage` and `target/release/triage` share SHA-256 `0ab83cb0e25c07fda9cdcd29e20d023481b1d2de8594f92ff5a587536900b237`. Commit `b12cbb2` is on GitHub `master`.

Recommended action: none.
## Card shortcuts name actions, not button slots (2026-11-13)

Nick: "I want triage cards to have fixed shortcut keys for each action, rather than for each location. Each action should have the same shortcut key no matter where it appears in the card."

`a` was a slot key, not an action key. The keydown handler ran `primary(c)`, so `a` acknowledged a bare reply, closed a reply's pane, and planned a report's next step, all under one letter. The button that showed `a` moved with the layout. Plain Acknowledge in the dock group had no key at all, and Acknowledge & close was `x` there but `a` whenever it held the primary slot. The 2026-11-04 request for `a` on Acknowledge had made the letter mean "whatever sits first".

The `KEYS` table in `ui/app.js` is now the only place a card shortcut is named, and it maps an action to one key: `a` Acknowledge, `x` Acknowledge & close, `p` Plan next step, `d` Do next step, `i` Dispatch, `A` Act, `I` Implement, `P` Plan into, `s` Skip, `l` Later, `t` Context, `v` Peek, `J` Jump, `r` Request final report, `R` Restore run, `o` Other, `n` Note. The dock draws every hint and every `aria-keyshortcuts` value from it, and the primary button advertises its action's own key beside Enter, so Enter still runs the primary. `CARD_KEYS`, built from the same table, routes the keydown handler; a key with no action, or an action with no key, is now visible in one place. `p` keeps one meaning: Plan next step, which starts its own session, on a report with an open step, and Dispatch with Plan preselected on every other card.

A report with an open step now keeps a plain Acknowledge button beside Plan next step, so `a` always has a button to press. The Dispatch button preselects Investigate, as `i` always did, instead of reusing the last mode chosen in the sheet. The keys sheet lists Enter, `a`, `x`, `p`, `d` and the dispatch presets in that order, and the README's keyboard paragraph states the rule. The shell cache is `triage-shell-v17`.

Tests. `tests/card-keys.test.js` pins the table, renders the dock for ten card shapes and fails any button whose hint, aria or primary Enter disagrees with its action's key, then calls every key's handler on the cards where it applies. `tests/ack-close-primary.test.js` adds the same check to the acknowledge layouts, `tests/plan-mode.test.js` expects `a` to acknowledge rather than run the primary and `p` to plan a report, and `tests/ui-checks.js` gains the `card-keys` scenario for the live page. `tests/sw-shell.test.js` derives the six caches it expects the worker to delete from the worker's own version, so the `triage-shell-v17` bump needs no edit there.

Gates. `cargo test --release` passes 352 unit tests plus the CLI, jump-preflight, priority and theme suites. `node --test tests/*.test.js` passes 124. `node --check` passes on `ui/app.js`, `ui/sw.js` and `tests/ui-checks.js`, `tests/smoke.sh` exits 0, and clippy reports nothing in the changed code.

Live proof. A scratch daemon on 127.0.0.1:7395 ran the built binary with a tmux stub and a throwaway db, and two `triage.info` events, one carrying `Recommended action: Add the missing regression test.`. The browser window is 576 px wide, so the desktop layout rendered in a same-origin 1000x640 iframe. The report card showed `Plan next step` as the primary with `p`, `Acknowledge` with `a`, `Do next step` with `d` and `Dispatch` with `i`, and its `card-keys` check returned `Plan next step=p`, `Dispatch=i`, `Do next step=d`, `Acknowledge & close=x`, `Request final report=r`, `Acknowledge=a`, `Skip=s`, `Context=t`, `Later=l`, `Peek=v`, `Jump=J`. A reply card with a pane, rendered from the same page, showed `Acknowledge & close` primary with `x` and `Acknowledge` beside it with `a`. Pressing `p` opened Dispatch with Plan checked; pressing `a` acknowledged the plain card, moved the deck and took the scratch queue from two cards to one. At 390 px the dock held its layout and hid the hints. The keys sheet listed 26 rows opening with `1-9 Pick an option`, `Enter Run the primary action on this card` and `a Acknowledge`.

Deploy. `triage.service` restarted at 09:41:03 PST with its original ExecStart. `~/.local/bin/triage` and `target/release/triage` share SHA-256 `84b5eec9fb84a994606f8097bae7502be51e546c7710d70fa62d7314936e00bf`; the live `/v1/queue` names shell `W/"a315aa636dd7b9f5"`, which matches `/app.js`, and `/sw.js` serves `triage-shell-v17`. The live inbox's card then read `Acknowledge & close` as primary with `x` and `Acknowledge` with `a`, beside `Dispatch i`, `Skip s`, `Context t`, `Later l`, `Peek v` and `Jump J`. Commits `398c930` and `890c196` are on GitHub `master`.

Recommended action: none.

## The next step is a choice, not a forced plan (2026-11-13)

Nick: "when there is a recommended action and next step is currently plan recommended step, you shouldn't force plan, just allow choice in new window. sometimes i want to execute next step but in goal mode but not plan."

The card he was looking at proves it. `done:dsh:session-9e9dba2d…:551` reported that six coldflow fires died at exit 87 and recommended changing the window-closed copy in `bin/autorules-coldflow-leads`; its only path forward was `Plan recommended step`, he typed "investigate and fix as reasonable" into the plan sheet's note, and the answer came back as `Plan`. The step he wanted run was planned instead, because the card offered no way to run it.

Two things were forcing plan. The primary button opened Dispatch preselected to Plan, and the tracker typed a plan brief into the finished session on its own: `plan_recommended_step` toggled `M-P` in the waiting pane, wrote a Plan brief and resolved the card before the user touched it. And when a waiting pane was reused, the next step landed in the session that had just reported and flipped its mode.

Removed the automatic handoff and `queue_turn_card`'s `live` parameter with it. Nothing is typed into a finished session unsolicited; a report's step now waits on its card.

The report card offers the choice where the user acts. `Plan next step` stays the primary (`a`/Enter, Plan preselected) and `Do next step` (`d`) opens the same sheet with Act preselected, so the step can run as goal work. Both ask for `/v1/cards/{id}/dispatch` with `new_window: true`, which `launch_brief` honours by skipping the waiting source pane; on dsh it skips the card's session the same way, so the next step never edits the conversation it came from. Plain Dispatch is unchanged and still continues the card's own session, which is the same-session behaviour Nick asked for on 2026-11-12. The shell cache moved to `triage-shell-v16` so a phone holding the old precache reloads into the new dock.

Tests. `investigation_step_becomes_a_plan_in_its_waiting_pane` and `investigation_step_stays_on_its_card_when_plan_mode_refuses` are gone, replaced by `investigation_step_waits_on_its_card_instead_of_a_plan_brief`, which asserts no `send-keys`, no swipe and no window. New: `new_window_dispatch_opens_a_window_instead_of_the_waiting_pane` (omp: no keys typed, one `--config` window), `dsh_new_window_dispatch_starts_a_session_of_its_own` (launch, no prompt, no plan decision), and `new_window_dispatch_starts_a_window_from_a_waiting_pane` (server route: `new-window`, no `send-keys`). The Node suite gained `tests/next-step.test.js`: the sheet records `dispatchWindow`, the request carries `new_window: true` for the next-step buttons and `false` for Dispatch. `ack-close-primary` asserts the primary label and the new `Do next step` button, and `plan-mode` expects the new `new_window` field.

Gates. `cargo test` passes 352 unit tests plus the CLI, jump-preflight, priority and theme suites; `node --test tests/*.test.js` passes 119; `node --check` passes on `ui/app.js` and `ui/sw.js`; `tests/smoke.sh` exits 0; clippy reports nothing new in the changed code.

Live proof. A scratch daemon on 127.0.0.1:7401 ran the built binary against a throwaway db, with a `triage.info` card injected carrying `Recommended action: Add both as read collaborators.`. In Chrome at 1440 wide the card showed `Plan next step` as the primary with `Do next step` in the dock; `d` opened Dispatch with Act checked, `a` opened it with Plan checked, and `Escape` closed it. With `fetch` patched to record and answer locally, the Launch button sent `{"mode":"act","note":null,"engine":null,"model":null,"thinking":null,"new_window":true}`, and the daemon's queue still held the card, so nothing launched. A 390x844 mobile render showed the two buttons in the dock with no overflow. The scratch daemon and its tab are gone.

Deploy. `triage.service` restarted at 08:55:48 PST with its original ExecStart (`--session random --model @kimi --thinking max --allow-host fedora.<tailnet>.ts.net`). `~/.local/bin/triage` and `target/release/triage` share SHA-256 `0d49df8a37f6c5a37ba9a53c645a1f44f4dd801c6f194982c6b5e01668c26e56`. The live `/v1/queue` names shell `W/"e9b1e3871f2e9c48"`, `/sw.js` serves `triage-shell-v16`, and `/app.js` carries `Do next step`.

Pending. The desk is an xrdp session with no client, so the live page produces no frames and its screenshots repeat the last painted one; the layout numbers were read from the DOM instead, and the button positions come from the scratch render above. The merge of pending repo work is recorded in the entry below.

## Repo cleanup: merging what was in flight (2026-11-13)

Nick: "clean merge everything make sure no data loss and then continue."

`master` sat 23 commits behind `origin/master` while its tree carried an uncommitted model-catalog fix, and `fix/dsh-implement-step` held a commit that reachable master never had. Backed every ref up to `~/Documents/backups/triage-premerge-20261113T083434.bundle` (verified complete) and stashed the tree, fast-forwarded to `origin/master`, then reapplied the stash. `README.md` conflicted in two places; both were resolved by keeping origin's newer prose and folding the catalog note into it.

The catalog work became `4bc5437`: `@role` entries are filtered against the unfiltered `omp models --json` catalog, so `@web` on `web/searxng` no longer reaches a launch that `omp --model @web` refuses while a role on a model outside `enabledModels` stays. The README's dsh effort paragraph now matches the host catalog, command-code routes included.

`ae01e29` (Implement mode) was cherry-picked to `2a3d74e`. Its dsh launch code predated five merges of drift, so `launch_brief` was rebuilt around origin's goal/plan arms: an implement dispatch on a session still in plan mode answers its plan decision, any other session takes the implement prompt, and a new session starts in goal mode with `launch_prompt` naming it from the task. `implement_launch_on_a_new_dsh_session_says_implement` now expects the merged prompt, which keeps origin's task-name prefix.

Left alone on purpose: `report-actions`, `fix/model-catalog-clean`, `triage-model-deploy`, `fix/model-catalog-retry-2` and `jcode-engine-install` are 26-28 commits of pre-rewrite history whose content origin already carries, so merging them would revert months of work rather than merge it. No branch, worktree or stash was deleted. The model-catalog stash is still in the stash list, though its content is now in `4bc5437`.

## Dispatch on a dsh card continues the card's own session (2026-11-12)

Nick: "make sure that when i dispatch action on a dsh card it dispatches into the same session as much as possible". The swipe log showed the gap: `done:dsh:session-ec42f928-…:1133` dispatched Investigate and launched `dsh:session-e8cd9b97-…`, `done:dsh:session-b44d73d2-…:1359` launched `dsh:session-cf41360e-…`, and a Plan into dispatch launched a new session, while dispatches from idle sessions kept theirs.

`dsh_track::launch_brief` reused a card's session only while the bridge state said it was idle, and never for Plan into. A session still running its goal, or waiting on an answer, sent the brief to a brand-new session, which is the second conversation Nick saw. dsh queues a prompt for the session's next turn, so that wait was not needed for a goal brief.

A goal brief (Investigate, Act) now is queued in the card's session whatever its state: `/v1/prompt` posts `session/prompt` with `mode: queue`. A plan or plan-into brief still needs an idle session, because plan mode and read-only permission are slash commands that take effect between turns; Plan into now reuses an idle session too, since the bridge arms its auto-approval on any launch, including one into an existing session. A session the host no longer lists starts a new session. A prompt the bridge refuses (`session is busy`, `session not found`) starts a new one as well, while any other prompt error is reported and starts nothing, because a timed-out prompt may already be queued and a retry must not do the work twice.

Tests. `dsh_act_on_an_idle_session_prompts_it_with_the_brief` and `dsh_plan_on_an_idle_session_relaunches_it_in_plan_mode` stand. New: a running session queues the brief and launches nothing, a session waiting on an answer does the same, the image rides that queued prompt, an idle session takes a Plan into relaunch, a busy one starts a new session for it, a session the host dropped starts a new one, a refused prompt starts a new one, and a prompt error that is not a refusal leaves the card queued with no launch. Mutation checks: restoring the idle-only guard fails the running, waiting and image tests; dropping the refusal fallback fails its test; excluding Plan into from reuse fails its test. All 354 Rust tests, 115 Node tests, both `node --check` runs and `tests/smoke.sh` pass. `cargo clippy --release` reports nothing in the changed code; its 38 warnings are older code.

Live proof. A scratch daemon on 127.0.0.1:7401 ran the branch binary against a throwaway db and the real bridge. The probe session `session-25f525f8-…` was running a `sleep 150` turn with an active goal when its card was dispatched Act: the answer was 200, the swipe read `launched dsh:session-25f525f8-…`, the host listed no new session, and the session's next events were a `read` and a `working_directory` call for the brief. The old code would have launched a second session there. The probe card was a hand-written row, because the tracker only cards finished turns. The probe session was archived and the scratch daemon and its files removed.

Deploy. Commit `3a6d2b1` is on GitHub `master` above `7a14881`. `triage.service` restarted at 11:08:05 PST with its original ExecStart. `~/.local/bin/triage` and the worktree's `target/release/triage` share SHA-256 `1cbeb0605896940d80bc6d9cfcc3b2d526f61c4cc80e3052ea7d56edf0ced6dd`. The live `/v1/queue` names shell ETag `W/"c1e3ef7289b654eb"`, `/sw.js` serves `triage-shell-v14`, and `/app.js` carries the new plan-into help text.

A live inbox renders the plan-into help without its old "in a new session" wording, checked in Chrome at 390x844. One browser scenario, `checkTriage('dispatch')`, still fails on the live inbox at `Act mode persists`: that expectation predates the app's current behavior, because `3637ab8` removed `d.dispatchMode = mode` from `setDispatchMode`, so a click on a mode segment is not remembered across a reopen. The note text still persists, and the working draft path is unchanged by this dispatch fix.

## Dictation died after its first run because a dead recogniser was never let go (2026-11-12)

Nick tested the a73d890 fix: "it worked in borwser once but stopped working after first time. in pwa enver worked. fix". So the result list was readable and the first phrase typed, then everything went quiet, and the phone app never typed at all.

Two field reports name the mechanism. DietApp's PR 44 found that iPhone "asks per recogniser" and that "after the app had been in the background, the recogniser could be left dead, and nothing noticed that its microphone never started" ([PR 44](https://github.com/cryptonomicon46/DietApp/pull/44)). A Ukrainian PR against the sergeant web app says `webkitSpeechRecognition` is present in an iOS standalone PWA but non-functional: `start()` silently starts nothing and `onresult` never arrives ([PR 53](https://github.com/SkOrDs-02/sergeant/pull/53)). WebKit's own permission manager refuses recognition while the page is hidden and caches the per-page grant for the `WebPageProxy`, not across a PWA cold start; a 2026 research note cites the still-open permission-persistence bug 215884 ([research](https://github.com/pmelab/gtd/issues/216)). pmelab's reading of `SpeechRecognition.cpp` finds no user-activation check, so a press is still the right trigger but the permission question is the gate.

The old code could not survive any silent start. `startDictation()` waited for `onend` to clear `S.dictating`; a recogniser that never fired an event left the run marked listening forever, every later press called `stop()` on that dead object, and `reloadIfStale()` refuses to reload a tab while `S.dictating` is set, so a stale phone app could not even pick up a fixed shell. That is the same shape as both reports above: one working run, then a microphone that answers nothing.

Fix, commit `7f6b0c5`. One recogniser per page, reused for every run and rebuilt only when its engine changes, because iPhone can ask for the microphone again for a new one. Every recognition sets `continuous: true`, which Safari 17 and later honour by keeping the session across pauses (`continuous` is partial before 17), so the page no longer starts a new run inside `onend`; Safari before 17 ends the run at a pause and the next press starts the same recogniser again. A start watchdog runs before `start()`: the first press on a page waits up to two minutes for the permission question, later presses four seconds, and a recogniser that still reports nothing is dropped with a message that names the microphone, Dictation and Siri. A stop the browser never answers ends the run after 1.5 seconds, any non-pause error ends it without waiting for `onend`, a pause that never ends does so after 2.5 seconds, a press while a start is still waiting cancels it, and a hidden page cancels the run because WebKit refuses speech on an invisible page. The microphone is no longer disabled while starting, so a stuck start cannot swallow the press that would recover. The shell cache moved to v15 on top of origin's v14.

Tests. `tests/dictation.test.js` gains fake timers and covers one recogniser across two runs, a silent start on the first and later presses, a stop that never answers, an error without `onend`, a pause that never ends, and a press cancelling a waiting start, with the array-like results and the unreadable-list case unchanged. `tests/ui-checks.js` dictation now has stubs that report starting, checks `continuous`, and checks the next press reuses the Safari recogniser. Mutation checks: creating a recogniser per run fails the reuse test, dropping the stop timer fails the dead-stop test, and waiting for `onend` on an error fails the real-failure test.

Gates. `node --test tests/*.test.js` passes 118, `cargo test --release -- --test-threads=1` passes 354, `node --check` passes on the UI files, and `tests/smoke.sh` exits 0.

Deploy. `triage.service` restarted at 2026-11-12 11:26:12 PST with its original ExecStart. `~/.local/bin/triage` and the branch's `target/release/triage` share SHA-256 e240b84e7cc73f16b610c174e3ba73ab0ecabff4d73d86818af833b5914dbcfc. The live `/v1/queue` names shell ETag `W/"8ff180fcb8f9c0a3"`, `/app.js` serves the same tag, and its bytes match the branch's `ui/app.js`.

Browser check. A daemon on 127.0.0.1:7361 ran the built binary against a throwaway db with a saved phrase. At 390x844 with mobile and touch emulation, `checkTriage('dictation')` passed through both fakes. The live inbox at https://fedora.<tailnet>.ts.net:7340/ loaded at 390x844 with `data-dictation` on, four microphones, no sideways scroll, and a 44 px enabled microphone in the New session sheet.

Pending. No iPhone was here. The next phone test should show the mic resetting when a recogniser dies and a toast naming the reason, instead of a button that answers nothing; in a home-screen app the first press may still ask for the microphone each launch, which is the still-open WebKit permission bug, not the page.

## The omp model list took the dsh catalog after the engine moved on (2026-11-12)

Nick: "triage mobile omp engine model selection doesn't work. fix"

`loadModels` read the Engine field when it started and wrote the answer whenever the read came back. Every engine change starts a read, and a dsh catalog read could outlive it by seconds while the bridge was timing out, which today it did for hours (`triage: dsh bridge: session list: dsh bridge unreachable: timeout: global`). So choosing dsh and going back to omp left the omp Model field filled with dsh models, or with none, and a pick could land on a row that changed under it. Reproduced on the live inbox: with the dsh catalog held for 1.8 s, the Model field read `Default kimi role (…)` under Engine `omp`, then `Default DSH Only` two seconds later while the Engine field still said omp.

The newest read now owns the pickers: a run that starts after another makes the older one drop its answer at each await. An engine change also empties the model, executor and effort option lists and the catalog behind them, so no field shows another engine's models while its own read runs. The server keeps its own guards; this is the sheet's choice of catalog.

Tests. A new Node test holds the dsh catalog open, switches the Engine field to omp, collects the omp catalog, then releases dsh and asserts each model field kept its own engine's catalog, plus that a dsh read still fills the dsh field. It fails on the old `loadModels` (`'Slow' !== '@kimi'` on the fallback and the options assertion) and passes on the new one. Three existing `loadModels` harnesses gained the `modelLoad` counter they now need. A new browser scenario `models` does the same against the real inbox and failed on the deployed old build with `the omp field keeps the omp catalog after a late dsh answer` and passes on the fixed one. The deployed `compose-stays` browser check was stale: it still expected a fast launch to show no toast, which stopped being true when a launch began announcing `Started · <pane>`. It now expects that toast.

The `picker` browser check could not run here: this desktop is an xrdp session with no client attached, so the page produces no frames, and the picker's entry transition never advances. The check fails at `phone picker starts at the left edge` because the dialog is still scaled 0.98 by its `@starting-style`, and every `closed()` wait in it depends on the exit transition firing the dialog's `close` event. Neither is this change; the `models` check avoids both by reading the dialog's `open` state and the row text.

Suite: all 344 Rust unit tests at the deployed master tip, both CLI tests, the four jump-preflight tests and the priority and theme tests pass, `tests/smoke.sh` passes, and all 115 Node tests pass. `cargo clippy --release` reports nothing new. The host sat at a load average near 45 throughout, and two timing-bound tests flaked in full runs: `cli::serve_with_explicit_db_without_home`, whose 5-second startup deadline, and the other session's `dsh_close_resolves_the_card_while_a_slow_archive_finishes`. Both pass alone, repeatedly, and each full suite passed on a rerun of the same tree.

Deployed. Another session pushed `3a6d2b1` (dsh dispatch) over these commits while they were being deployed, so the build went up twice: first from `7a14881`, then from the master tip that carries both fixes. `~/.local/bin/triage` and `target/release/triage` share SHA-256 `1cbeb0605896940d80bc6d9cfcc3b2d526f61c4cc80e3052ea7d56edf0ced6dd`; `triage.service` restarted at 11:16:22 with its original ExecStart; `/v1/queue` answers 200 with shell `W/"c1e3ef7289b654eb"`; the served `/app.js` carries the fix and `/sw.js` serves `triage-shell-v14`, so a phone holding the old precache drops it and reloads into the fixed sheet. An earlier deploy by another session at 10:57:46 served no fix and `triage-shell-v13`; it was replaced at 11:03:38 and again by the master-tip build at 11:16:22. The `models` browser check passes against the live daemon and failed against the same URL before the fix.

Commits `c4b7357` (fix), `a27b9e1` (shell cache v14) and `7a14881` (stale toast check) are on GitHub `master`, under another session's `3a6d2b1`. The main checkout still sits at `da36183` with another session's uncommitted `README.md`, `src/server.rs` and `src/server/tests.rs`, so the next build there needs a pull first. A stash named `goal-brief-path-uncommitted` from the `fix/goal-brief-path` work sits in the shared repo; it was left untouched.

## Dictation read a result list that has no iterator, so no words ever arrived (2026-11-12)

Nick reported that dictation still did not work after the Safari support shipped: "tried on ios. dosen't work. fix". The card said the feature worked on iOS Safari.

The engine detection and the press handling from commit `399afa3` were in place: the inbox found `webkitSpeechRecognition`, started it inside the press, and restarted after Safari's pause. The words never arrived anyway. `recognition.onresult` spread `event.results`, and a `SpeechRecognitionResultList` is array-like: `length` plus an `item()` getter, with no `@@iterator`, as MDN documents ([SpeechRecognitionResultList](https://developer.mozilla.org/en-US/docs/Web/API/SpeechRecognitionResultList)). `[...e.results]` therefore throws `TypeError: results is not iterable` on the first spoken word. The throw happened inside the event handler, so nothing was inserted, the run stayed marked listening, and the microphone looked live while the field stayed empty. That is the same code Chromium runs, so the inbox never typed dictated words in Chrome either; Nick's first real attempt was the phone. The card's premise was wrong on both engines.

Fix, commit `a73d890`. `readResults(e)` walks `e.results` by index from `resultIndex` and keeps the final entries. The handler wraps its work in a try/catch that sets `run.error` and aborts, so an unreadable result ends the run and toasts the browser's message instead of leaving a microphone that looks open. Two older-Safari hazards in the same path went too: `applyDictionary` builds `(^|[^\p{L}\p{N}])` with a capture group instead of a lookbehind, which Safari before 16.4 rejects when the expression is constructed, and the sheet checks its status key with `Object.prototype.hasOwnProperty.call` instead of `Object.hasOwn`, which Safari before 15.4 lacks. `service-not-allowed` now says to turn Dictation and Siri on, which is what it means on iOS.

Tests. The Node tests hand back array-like result lists, as both browsers do, instead of arrays: `list()` builds `{length, 0: …}` and `final()` wraps final results. Four new tests cover the array-like list, an unreadable list ending the run with its message, a status sheet with `Object.hasOwn` removed, and a guard that `app.js` contains no `(?<!`. Mutation checks: spreading the list again fails the two dictation tests, and dropping the try/catch fails the unreadable-list test.

Gates. `cargo test --release` exits 0 (339 + 2 + 4 + 1 + 1 + 1 passed), `node --test tests/*.test.js` passes 114 tests, `node --check` passes on both UI files, and `tests/smoke.sh` exits 0.

Deploy. `triage.service` restarted at 2026-11-12 09:16:37 PST with its original ExecStart. `~/.local/bin/triage` and `target/release/triage` share SHA-256 741e92d42481cecc1413408c660dcb7d60883b0d. The live `/v1/queue` names shell ETag `W/"5e7b85b88bdb8a19"` and `/app.js` serves the same one.

Browser check. A daemon on 127.0.0.1:7351 ran the deployed binary against a throwaway db. At 390x844 with mobile and touch emulation, `checkTriage('dictation')` passed with array-like result lists through both the on-device fake and the Safari fake. The live inbox at https://fedora.<tailnet>.ts.net:7340/ loaded in Chrome at 390x844 with no console messages, no sideways scroll, `data-dictation` on, and a visible 44 px microphone in the New session sheet.

Pending. No iPhone was available here, so the fix is proven against the API shape both browsers return, not on Apple hardware. Nick's next press on his phone is the real check; if it still says nothing, the toast that now names the browser's error text is what to send back.

## Dictation reaches iPhone and iPad Safari through its speech service (2026-11-12)

Nick asked for triage dictation on iOS Safari. The inbox already dictated into the Note, Other, Peek, New session and Dispatch fields, but only through `SpeechRecognition.available()` and `processLocally`, so the microphones appeared only where a browser could promise on-device recognition: desktop Chrome 139+ and Firefox 160+. Safari exposes `webkitSpeechRecognition` with neither, so Settings said that browser could not keep the speech on the device and every microphone stayed hidden.

Safari can dictate. iOS 14.5 or later ships the W3C Web Speech API behind that prefixed name, sends the audio to Apple's speech service, needs the inbox on HTTPS or localhost, and starts recognition only inside the press that asks for it. Siri and Dictation must be enabled in the device's Settings, which a page cannot set.

The inbox now picks the engine by capability in `speechEngine()`: it reads `SpeechRecognition` or `webkitSpeechRecognition`, takes the on-device path only when `available()` and `processLocally` exist, and otherwise starts the browser's speech service without `processLocally`. The Settings sheet gained an `online` status that says the words leave the device for that service. `toggleDictation()` starts the service engine before its first await, because Safari refuses a recognition started later in the press. Safari also ends a run at the first pause, so `afterDictation()` starts the next run itself after a run that heard words, and a second press calls `stopDictation()`. A run that heard nothing ends the press with the existing `no-speech` toast, so a quiet room cannot hold the microphone open, and `DICTATION_PAUSES` treats `aborted` and `no-speech` as pauses rather than failures.

Tests. `tests/dictation.test.js` gained a Safari stub with no `available()`, no `install()` and no `processLocally` that ends a run at will. It covers the press starting the recognizer before the promise settles, the restart after a pause, the quiet pause ending the press, and `not-allowed` toasting and staying put. The old test that expected a `webkitSpeechRecognition` engine with `processLocally` to stay silent now covers an insecure context, no engine, and a non-function engine instead. `tests/ui-checks.js` `dictation` now runs its second half against the Safari stub: mics visible at 390x844, recognizer started without `processLocally`, listening again after the pause, and a press stopping it.

Mutation checks. Ignoring `webkitSpeechRecognition` fails the four Safari tests; inserting an `await` before the service start fails the gesture test; dropping the restart fails the restart assertion.

Gates. `cargo test --release` exits 0 (339 + 4 + 2 + 1 + 1 + 1 passed). `node --test tests/*.test.js` passes 112 tests, `node --check` passes on both UI files, and `tests/smoke.sh` exits 0. One earlier suite run failed `cards::tests::active_goal_holds_reply_card_until_grace_ends` and another failed `cli::serve_with_explicit_db_without_home` while the machine carried a load average near 114 from other sessions; each passed alone, and the final full run is green.

Commit `399afa3` on `fix/ios-safari-dictation`, based on `8e77dee`.

Deploy. `triage.service` restarted at 2026-11-12 08:20:39 PST with its original ExecStart. `~/.local/bin/triage` and `target/release/triage` share SHA-256 932222cfb1fffe522f56456689b83dda7f0417cac1be98274e20d819ee2b53e3. The live `/v1/queue` names shell ETag `W/"1a9faa62d871abc9"`, `/app.js` serves the same ETag and carries `webkitSpeechRecognition`, and `/v1/dictation` still holds Nick's empty settings.

Browser check. A second daemon on 127.0.0.1:7350 ran the deployed binary against a throwaway db. At 390x844 with mobile and touch emulation, `checkTriage('dictation')` passed both halves. The live inbox at https://fedora.<tailnet>.ts.net:7340/ loaded at 390x844 in Chrome with no console messages, `data-dictation` on, and the Safari engine stub showed the leave-this-device copy. Screenshots were not taken because the shared Chrome daemon timed out on them.

Pending. No iPhone or iPad was available here, so the Safari path is proven through a stub that matches Safari's documented API, not on Apple hardware. Nick's first dictation on his phone is the real check; if iOS reports `no-speech` at every pause instead of after speech, the restart in `afterDictation()` is the line to revisit.

## Archived dsh sessions resend the prompt they blocked, and triage stops collecting card images (2026-11-11)

Nick reported that a dsh session ignored his follow-up, "no you don't get it i don't need images collected at all unless i ask for them". He also asked that triage stop collecting images from agent turns for every engine, keep sending images from Dispatch and New session, and fix the Close timeout.

Diagnosis. Close on session session-06f0739f-e33d-4fca-9dbf-364f489eead5 sent dsh `workspace/archiveSession` through the bridge with the 30 s action timeout. dsh took more than a minute, so triage answered 422 "dsh bridge unreachable: timeout", but dsh finished the archive anyway. The card stayed queued and looked unclosed, and retries archived the session again. Nick's follow-up, typed after the archive, was then refused: dsh's archived-session gate ends every turn of an archived session as `blocked` before any model call, and the web UI shows that as a finished turn with no reply. The prompt text survives only in the `agent/inbox/spliced` event with `source.kind` `user`. Archive-time notices splice with `tool-jobs` or `tool-goal`, never `user`.

Fix 1, dsh-tools, branch `fix/archived-prompt-restore`, commit 62ba713. dsh-host restores an archived session that blocked a user prompt. The restore runs when the last `turn/end` is blocked, no `turn/start` follows it, the end is at most 10 minutes old, and a `user` splice sits between the previous end and this one. The bridge then unarchives the session and resends the prompt once per blocked end. The same commit stops the bridge from emitting tool-result images. `TestBlockedPrompt` covers the seven cases. `TestRestoreResendsABlockedPrompt` covers resend order, no second resend on the same cursor, and dedupe by handled sequence. Mutation check: dropping the `source.kind == "user"` filter fails the `tool-jobs` case. `go vet` and `go test -race -count=1 ./...` pass. The branch is not merged: the fast-forward into `~/Documents/projects/dsh-tools` was refused because that checkout has uncommitted `README.md` and `worklog.md` edits from another session. The installed `~/.local/bin/dsh-host` has SHA-256 prefix 0aac360bd7e49702. It is not restarted.

Fix 2, triage Close, commit 8e77dee. Close waits up to 2 seconds for the archive. If dsh has not answered by then, Close resolves the card and dsh finishes the archive in the background. A refusal that arrives inside that wait returns the error and keeps the card queued. A late failure is logged to stderr only. The constant `ARCHIVE_TIMEOUT` (120 s) bounds the archive call itself. The plan placed it in `src/dsh.rs`; it lives in `src/cards/dsh_track.rs` because only Close uses it. Tests: `dsh_close_resolves_the_card_while_a_slow_archive_finishes` and `dsh_close_keeps_the_card_queued_when_the_archive_fails_fast`. Mutation check: waiting for the whole archive instead of the grace fails the slow test, which reported Close taking 4.004 s.

Fix 3, triage card images, commit 8e77dee. Removed: `CardImage`, `Card.images`, `turn_images` for omp and dsh, the `/v1/cards/{id}/image/{index}` route, the card image store in `src/media.rs` (its byte sniffing moved to `src/uploads.rs`), the bridge `images` field in dsh-tools, and the `Images (n)` fold the earlier commit `c394fb5` added, which had only hidden the thumbnails. Kept: Attach image and paste on Dispatch and New session, the `uploads/` store, and the handoff to each engine. Old `triage.db` rows with an `images` key still deserialize because `Card` has no `deny_unknown_fields`.

Verification. `cargo test --release` passes. `node --check` on both UI files and `node --test tests/*.test.js` pass. `cargo build` and `tests/smoke.sh` pass. `cargo clippy --release` reports nothing on lines this change adds; its existing warnings sit in untouched code. One service worker test pinned the old cache names; it now keeps `triage-shell-v13` and expects every other cache deleted. The rebase onto origin/master had no new commits, so no rerun was needed.

Deploy. `triage.service` restarted at 2026-11-11 20:56:46 PST with its original ExecStart (`--session random --model @kimi --thinking max --allow-host fedora.<tailnet>.ts.net`). `~/.local/bin/triage` and `target/release/triage` share SHA-256 256054c5e7203136a63e2ba8f723823d455356ab034cfe1d49c4db7ea719eab2. Live checks: `/v1/queue` has no `images` key, `/v1/cards/x/image/0` returns 404, the `/app.js` ETag matches the shell ETag `W/"ab0accf5c3e54f49"`, and the served worker names `triage-shell-v13`.

Browser check. The inbox at https://fedora.<tailnet>.ts.net:7340/ loads in Chrome with no console errors or warnings, no card image markup, and no horizontal overflow at 1440x900. The 390x844 request gave a 500 px viewport in this window; at that width there is still no overflow and no image markup.

Session 06f0. Unarchived through the dsh web UI with the Archived only view and its Unarchive session control. The archived list no longer names it. Resent the prompt verbatim through `POST /v1/prompt`, which returned `{"ok":true}`. The session log then gained `turn/start` at seq 1129 and `step/start` at seq 1131, so the prompt ran.

Pending. `dsh-web.service` still runs the old dsh-host until Nick restarts it. Live proof of the auto-restore on the next archived session waits for that restart, which ends every live dsh session, so Nick times it.

## Completed dsh goals report past a stale running flag (2026-11-11)

Nick reported, "dsh completed is not reporting back to triage. fix"

`report_sessions` skipped every dsh session whose bridge state had `running=true`, even when its goal was `complete` and its event cursor already sat at a completed `turn/end`. The tracker never read that turn and never queued its report. dsh sets `goalPhase=complete` during the closing turn. Accepting every running completed goal would report an earlier round too soon.

The tracker now reads completed goals whose `running` flag is stale and reports only when the session cursor equals the newest turn's end. Later events hold the report until the closing turn ends. Other running sessions keep their existing waits. README records the cursor rule.

Two regression tests cover the terminal state and the closing turn. The terminal-state test failed with no card on the old code. The closing-turn test caught an earlier-round card before the cursor guard existed. After the rebase onto `c394fb5`, all 345 Rust tests, 103 Node tests, both JavaScript syntax checks and `tests/smoke.sh` passed. The release binary read a disposable bridge with `running=true`, `goalPhase=complete` and the cursor at a completed turn, then queued the expected report card.

Commit `e90807f` is on GitHub `master` after `c394fb5`. The deployed and release binaries share SHA-256 `b23ce5b9d46053a635b5cf97eb3990f95442f92834aa29867ecb2ee817079505`. `triage.service` restarted with its original ExecStart. `/v1/queue` answers 200.

## The fourth Other button did nothing in an old tab (2026-11-11)

Nick corrected the earlier report: "the problem was the the 4th button other ansewr doesn't do anything when clicked" on the eight-question caller-review card. The empty-submit path was real, but it was not this click.

The row appears on a tab older than `3637ab8`: `questionView` rendered Other, while that version's `toggleOther` returned early for findings, so the click was dropped and no swipe was written. The same tab also predates `a1a2add`'s shell check, so it could not notice a deploy and would keep the dead button. A scratch daemon serving that app.js reproduced the silent click. A current tab could also lose the click to a pending action or a card swap, and the opened field could land below the fold.

`toggleOther` now opens whenever the row is offered; pending, swap and answerable checks no longer swallow the click. The field scrolls into view and then takes focus, so the on-screen keyboard cannot hide it. The digit after the last option opens Other too, for the fourth button counted by row. The worker is `triage-shell-v12`: on activate it asks every open tab whether it runs this shell and reloads the ones that do not answer, which reaches a tab the shell check cannot.

Two Node tests cover the click while another card acts and the fourth digit; two cover the worker's ping and reload. All 103 Node tests, 343 Rust tests and `tests/smoke.sh` passed. Chrome at a desktop viewport and at 390x844 touch showed the click opening and focusing the field, key 4 doing the same, and the field scrolled into view from below the fold.

Commit `638162f` is on GitHub `master`. Later builds carry it: live `/app.js` matches that commit's file, `/sw.js` serves `triage-shell-v12`, and the live shell is `W/"df89ec1b7ee57fca"` under `triage.service` with its original ExecStart. The deploy at 19:41 was superseded by those builds.

## A settled plan gets an implement step (2026-11-11)

Nick: "fix problem with plan mode in dsh. it doesn't prompt next step as implement (design done, move forward) but jsut reocmmend acknowlegd and close." The complaint was exact. A plan-mode session ends holding a design, and triage had no way to carry one forward. The Dispatch sheet's four modes could investigate, act, plan, or plan into an execution model, and every one of them sent the same prompt, `Read the brief at <file> and carry it out.`, so a second Plan planned the design again and the only other offer on the card was Acknowledge & close.

The live logs show the shape. dsh plan sessions start through the `/plan` command with that brief prompt as its argument (`session-bc65bbc3`, `command/run name=plan args=" Read the brief at …/triage-brief-b7ff174f….md and carry it out."`, then `plan/mode active=true`), and the plan review path never fired: the live inbox has no `plan:dsh:` and no `plan-ready:dsh:` card in any of its 1,960 info, 219 ask and 143 plan events. So the implement step was missing from the prompt, from the mode list and from the card's next step, not hidden behind a broken review.

`DispatchMode::Implement` closes that. Its brief says the plan the card holds is approved and settled: confirm the steps still hold, make the changes, run the checks, ship them through the project's normal pipeline, and do not propose another plan or ask for approval again. Its prompt reads `Implement the plan in the brief at <file>: carry out every step and report the result.`, so the harness is given an implement instruction instead of the brief a second time. On dsh, an idle session still in plan mode is answered through the plan decision instead of prompted, because a prompt in plan mode is planned again: that leaves plan mode, moves the permission from read-only to danger-full-access, and sends the approved plan on. Any other idle session gets the implement prompt, and a new session starts in goal mode with the same instruction. `I` preselects the mode, and the sheet's segment, the keyboard help and the README carry it.

Tests. Two dsh tests pin the split: a plan-mode session posts `/v1/plan` with `decision: approve` and posts no prompt or launch, and an idle session posts the implement prompt and no plan decision. A third asserts the brief starts `# Implement: `, carries the settled-design instruction and leaves out the plan report section the plan brief keeps, and a fourth asserts a new session's launch carries the implement prompt in goal mode. `dispatch_mode_parse_accepts_known_modes_only` covers the new token, and the finding-question refusal now names implement. All 339 Rust tests, 97 Node tests, both JavaScript syntax checks, `tests/smoke.sh` and `cargo clippy` on the changed code are clean.

Live, a scratch daemon on 7401 with the branch binary served the sheet at 390x844 and at the window's 576 CSS pixels: Implement sits between Act and Plan in the segmented control with no horizontal overflow, `I` opens the sheet with the mode preselected, and the help dialog lists it. The route accepts the mode: a dispatch with `mode: implement` and an executor returns 400 `executor needs mode plan-into` instead of `unknown mode`, and a mistyped mode still returns `unknown mode`.

Commit `ae01e29` is on branch `fix/dsh-implement-step` above `da36183`, built in the `dsh-implement` worktree. It is not merged and not deployed: the live `triage.service` binary is the plan-refine session's deploy from 18:53, and the main checkout holds that session's uncommitted `README.md`, `src/server.rs` and `src/server/tests.rs`. Merging this branch would touch `README.md`, so the merge waits until those changes land.

## Refine plan approved the plan instead of refining it (2026-11-11)

Nick: "triage refine plan doesn't actually trigger refine plan in omp triage integration". A plan card's Refine answer pressed Escape and then typed the note right behind it. In omp the pair reaches the review in one input burst: a scratch review was still on screen after Escape plus typed text, with its help line switched to the body keys because the note's characters had run as overlay shortcuts. The Enter that follows then confirmed the row still marked `❯ Approve and execute`. A Refine answer therefore ran the plan. A live scratch plan proved it: answering Refine through the daemon created `/tmp/omp-refine-proof.txt` and left plan mode.

`answer_plan` now reads the review's option rows and the row its `❯` marks, steps Down or Up toward `Refine plan` one press at a time, and re-reads the screen after each, because omp skips a disabled row. It confirms only when the marked row is `Refine plan`, so a Refine can never submit Approve. It then waits up to two seconds for the overlay to close with plan mode still on, and only then types the note. An overlay that stays open fails as `plan review did not close`, and one that left plan mode fails as `plan review approved the plan instead of refining`; either way the card stays queued. Escape is never sent. `plan_review_options` in `src/omp.rs` parses the rows between the review's two `├` rules and skips the title, the execution slider and its model hint.

Tests. A new parser test reads the checked-in review capture and a moved selection, and rejects a header without rows. `plan_answers_approve_refine_and_reject_invalid_refinements` now asserts three Down presses then Enter, the note after the pick, and no Escape line at all; the fake tmux renders the review's rows and moves its marker on Up/Down. A new `plan_refine_refuses_a_review_that_approved_instead_of_refining` plays a screen whose review closed without plan mode and asserts the error, the unswiped card and that the note was never typed. The server route test renders the same overlay and requires the pick before the note. Reverting to Escape failed the route test and the cards test. All 351 Rust tests, 103 Node tests, both JavaScript syntax checks and `tests/smoke.sh` passed, and `cargo clippy` reports nothing in the changed code.

Live, a scratch daemon on 7396 with the release binary drove a real omp review: the answer returned 200, the pane read `Refine plan: enter a follow-up prompt.` with plan mode on, the note ran as a planning turn, the next review carried a `Risks` section and `/tmp/refine-live2.txt` was never created.

Commit `0ad1863` is on GitHub `master` above `bdac391`. The fix first went live at 18:53:19 from the `omp-plan-refine` worktree (SHA-256 `9dea8f4f81b09e544c370088256b3ae64f84da068fe829c1f825959168646491`). The notification-removal build `2eb305f`, pushed above it, replaced the installed binary at 18:59:50; that binary carries the new refine strings and the live `/v1/queue` answers 200, so the deployed daemon has the fix. The main checkout still holds the models session's uncommitted files at `da36183`, so its next build needs a pull first.

## An empty Other answer said nothing and looked broken (2026-11-11)

Nick: "otehr answer here doesn't work. fix", against a finding card with two questions. The flow itself held in a fresh tab: a click on Other opened the field, typed text recorded and moved to the next question, the review quoted it, and Dispatch carried `{text}`, which the server stored as `Decision: Other` with the typed `Direction:` in the brief.

Two paths failed without a word, and both read as a dead control. An empty or whitespace submit returned before doing anything, leaving the field open and the question where it was. Past the last question the review step took over while `otherAllowed` still said yes, so `o` and Escape reached a row that was not on screen.

`sendOther` now toasts and announces "Type an answer first." and keeps the field focused, as Plan's Refine path already did. `otherAllowed` is false once the shown step is past the last question; a plain finding still offers no Other, and a question that disallows custom text still hides it. A click on Other while an action is in flight says so instead of dropping it.

Two new Node tests cover the empty submit and the review step; both fail on the old code. The `finding-other` browser check now clicks the Other row and its Submit button rather than dispatching `o` and a synthetic submit, and asserts the empty-submit message. All 103 Node tests, 349 Rust tests and `tests/smoke.sh` passed. Chrome at 1440x900 and at 390x844 with touch showed the message, the field staying open, the typed answer advancing and a quoted review row, and `finding-other` passed at both.

Commit `bdac391` is on GitHub `master`. The installed and release binaries share SHA-256 `f4eef7720fe6592af73f219695f385efdea6a7b67e778f334372f691b460a5aa`, the live shell `W/"adb615ecf2134c84"` matches `/app.js`, and `triage.service` restarted at 18:36:17 with its original ExecStart.

Nick reported the same dead Other at 18:25 on the eight-question caller-review card. That card was answered with options at 18:27 and left no Other swipe, so the failed click wrote nothing. A tab older than `3637ab8` still renders Other on a finding's question through `questionView`, while its `toggleOther` returns early for findings; that is the one version that both shows the row and drops the click. Such a tab also predates the shell check, so it cannot reload itself. The 18:36 build's shell differs from every earlier one, so any tab with the check reloads on its next queue read, and a tab older than `a1a2add` needs one manual reload before its Other opens the field.

## Autorules audits post one card per finding (2026-11-11)

The producer change in autorules required no triage code. Triage's README now says that caller review and supplier prune group a fire's findings on one card, while autorules audits and Upwork analysis post one plain finding card per finding. Commit `ef2a986` updates both event-input and scope descriptions. The merged autorules producer passed its scratch-daemon proof in Chrome on desktop and mobile, with each card showing one finding and one decision.
## dsh names the sessions triage launches (2026-11-11)

A triage launch named its dsh session after the card title, cut at 60 characters and often mid-word. The pin was the whole cause. dsh's title service treats a caller rename as a user title, which stops automatic generation. The model titler that `~/.dsh/cordis.patch.yml` newly enables could never name a triage session.

A plan or plan-into launch now sends no title. Its brief prompt opens with the card's task, because dsh's first-prompt titler reads the first `user` message and the `/plan` command records that prompt as one. A goal launch cannot be named that way. `/goal` creates a goal, whose rounds carry source `goal` and not `user`, which leaves dsh nothing to read. It keeps a title from triage, the task cut between words at 60 characters and inside the 80 bytes dsh keeps.

Adoption lost the title it matched on. A timed-out launch now adopts the single session listed in its workspace directory after the launch began, plus the title when the launch sent one. Two matches leave the timeout error. A card then never points at a session its launch did not start. `Launch` carries the dsh workspaces root for that directory, read from the same flag the ignore list uses.

The plan-into test asserts no `title` and a prompt that opens with the card's task. The goal tests assert a cut between words and a CJK title inside 80 bytes. Five adoption tests cover the directory match, a goal title, two fresh sessions, a fresh session elsewhere and the workspace directory a workspace launch starts in. Restoring the pin failed the plan-launch test. Dropping the uniqueness guard failed the two-session test. All 349 Rust tests, `cargo clippy` and `tests/smoke.sh` passed. The jump preflight suite timed out once under concurrent runs and passed on rerun.

The deployed binary was checked live. A scratch daemon on 7395 against the live dsh host launched a plan probe. Its session carried the title `Naming probe launch`, dsh's three-word fallback from the prompt. A goal probe carried `Naming probe goal title cuts on a word boundary and never`, 57 characters ending on a whole word. The deployed binary gave `Final naming probe` for the same plan probe afterward. All three sessions were archived. Commits `dce23d6` and `417915d` are on GitHub `master`. The deployed and release binaries share SHA-256 `9e8d14ca8f0231c38416ee888055ca376d5f94e70b49fc2701be63669991a0b4`, `triage.service` restarted at 18:09:06 with its original ExecStart, and `/v1/queue` answers 200. The model titler still waits on the `dsh-web.service` restart, which is Nick's. Until then dsh's three-word fallback names the rows.

## A dsh execution effort waits for its execution model (2026-11-11)

The New session sheet offered an Execution effort on a dsh launch whose Execution model stayed at Default: `refreshEfforts` filled the effort list from the catalog default model, so Plan into showed `high`, and Start answered 400 `execution effort needs an execution model`. dsh changes a reasoning effort only along a model, and dsh-host keeps no session model to attach a stray effort to at approval, so the sheet cannot send that pair and the daemon's refusal stays as the backstop.

The executor effort now follows the execution model alone. For dsh the picker lists no level until one is chosen, its Default row reads `needs an execution model`, a chosen model's declared levels appear, and a level chosen for one model is dropped when the model returns to Default. That label moved out of `loadModels` into `refreshEfforts`, which now owns it. A dsh plan card follows the same rule, and both plan pickers reload the shown card's catalog when they open, because the levels of the card just left stay in place otherwise. omp is unchanged: an effort alone becomes `@smol:<level>`.

A scratch daemon on 7341 with the live dsh catalog showed the sheet at 1440x900 and 390x844: Execution effort `Default needs an execution model`, a picker offering only Default, then `off low high max` after choosing `deepseek-official/deepseek-flash`. Removing the empty-level guard failed the two Node assertions that cover it; restored, all 101 Node tests, 344 Rust tests, both JavaScript syntax checks and `tests/smoke.sh` passed, and the `plan-into` browser check passed in Chrome. `/v1/sessions` still answers the refused pair with `execution effort needs an execution model`.

Commit `8f40436` is on GitHub `master`. The deployed and release binaries share SHA-256 `1c637c4e92a3847d87f48be1d0abcb078c01348de2d20395e75b9a0873db49af`; `triage.service` restarted at 17:04:33 with its original ExecStart, `/v1/queue` returns 200, the shell ETag `W/"0b237a10a5ccfa24"` matches `/app.js`, and the live sheet showed the guard at 1440x900 and 390x844. One live tab kept the older script until it reloaded. The main checkout still sits at `da36183` with the models session's uncommitted files, so the next build there needs a pull first.

## The model pickers offer only models that answer (2026-11-11)

Triage exposed `@web`, which `omp --model` rejects, and catalog rows that failed their probes. The catalog probe classified 193 rows as `pass`, 155 as `fail` and eight as `thinking-bug`. All 10 google-antigravity models answered at the probed default level. The `thinking-bug` rows answered at `off` after their advertised default-level effort failed.

`roles_from_config` now drops configured roles whose models are outside the omp chat catalog. The 0.8.2 dsh-llm-fallbacks plugin was upgraded to 0.8.6. The curated `enabledModels` list has 180 selectors and is backed up at `~/.omp/agent/config.yml.bak-models-verify-20261111-153050`.

All configured omp roles except `@web` answered. The startup default, `@kimi max` and the unqualified `@kimi` answered. The startup default is `amazon-bedrock/global.anthropic.claude-fable-5-1`. The bare default role `@default` failed with a Bedrock data-retention error. The 341-model catalog pass cost $9.33. The six dsh selectors in the original triage list answered at `high`; all three Command Code models answered at `off` because they declare no effort. The active dsh catalog includes 11 selectors, two fallback chains and three Command Code routes. The mutation check failed the regression test as intended, then the restored code passed. All 352 Rust tests, 100 Node tests, JavaScript syntax checks and the smoke script passed on the rebased branch. Chrome showed the `web` free-text row and `@kimi` on desktop and mobile. The rebased branch has not been deployed or pushed. The dsh-tools README and worklog remain uncommitted because its checkout held another session's edits before this task.

The install leaves `dsh-web.service` running its old plugin code until a service restart. Nick owns that restart. The source drift in chezmoi also remains open.

Recommended action: reconcile `~/.local/share/chezmoi/private_dot_omp/private_agent/private_config.yml` with live `~/.omp/agent/config.yml`, including the default role and curated `enabledModels`, preserve its pending edits, then commit the file.
## Start answers before a slow dsh launch finishes (2026-11-11)

Nick: "ive asked it earlier to always instant return startin tg sessions on the fe and leave all time comsuming stuff to the be, but it was still stuck after starting one session (first one was isntant) second one took forever." The earlier fix closed the New session sheet before the daemon answered, but `POST /v1/sessions` still awaited the whole launch, so the `Starting…` toast sat there for as long as the launch took. `triage.service` logged a 120-second one at 15:48:56: `POST /v1/sessions -> 400 dsh bridge unreachable: timeout: global`.

Measured on the live host, the slow part is one dsh call, not the host: `GET /v1/sessions` (dsh's `session/list`, which projects every session) took 0.11 s typical with 5 s, 8.2 s, 9.0 s and 10 s stalls, while `GET /v1/models?fresh=1`, `GET /v1/pending` and `GET /v1/events` at the same instants answered in 2–46 ms. A dsh launch was five host calls deep, one of them a `session/list` taken before the launch to tell it from the sessions already there; session logs show create-to-rename gaps of 3.7 s and 11.7 s, and the bridge logged `session/create: context deadline exceeded` at 07:38:23. The tracker treated any read over three seconds as a dead bridge, so a slow list cost thirty seconds without cards and printed `dsh bridge unreachable` every few minutes while it lasted.

Start now waits two seconds and otherwise answers `202 {"ok":true,"starting":true}` while the launch runs on in the daemon, up to the same two minutes. The worker sends its outcome once; a watcher turns a failure after that answer into an `info` card titled `Could not start the session` carrying the bridge's error and the prompt, so a background failure is never silent. A fast launch keeps its `200` and pane id, and a fast failure keeps its `400`, its error text, the sheet reopening and the prompt restored. The pre-launch list is gone: adoption matches a session whose `updatedAtMs` is at or after the launch began, which also stops an empty snapshot from adopting an older session with the same title. The tracker reads `pending` first, and a failed or slow `session/list` now skips one poll and retries three seconds later instead of backing off thirty.

No change to `dsh-host`: another `/v1/launch` shape would need `dsh-web.service` restarted, and that ends every live dsh session. The daemon no longer waits on it, so its latency stays where it belongs.

Tests. Three new Rust tests cover the `202` before a five-second launch answers, the failure card, and a `400` for a bad mode that never reaches the grace; three new dsh tests cover the missing pre-launch list, freshness-only adoption and the one-poll retry. Reverting the behaviour failed all five plus the new Node test, and each passes again with it restored. All 343 Rust tests, 98 Node tests, both JavaScript syntax checks and `tests/smoke.sh` passed. `cargo clippy` reports nothing in the changed code.

Live on the deployed release binary (SHA-256 `d900e972033cfdc740cce7b2f19af32dbb78a901ff581c5427572ad809d68b64`, the same as `~/.local/bin/triage`): a scratch daemon on 127.0.0.1:7395 with a Go fake bridge that holds a launch for six seconds answered `202` in 2.003 s; a fake that fails after four seconds answered `202` in 2.002 s and then queued `Could not start the session` with `dsh bridge unreachable: connection reset by peer`; a fake that answers at once returned `200 {"ok":true,"pane":"dsh:session-fast"}` in 1.2 ms. `triage.service` restarted, `/v1/queue` returns 200, the shell ETag `W/"20f6aa0c8d8fa898"` matches `/app.js`, and Chrome at 390×844 rendered the inbox and the New session sheet with no console errors.

Commit `355ffd3` is on GitHub `master` above `9fa4e2d`.

## Finding questions show only the current finding

Audit cards repeated all findings and agent directions on every question screen. The current finding appeared inside a long five-line question in the title. Nick asked for each screen to show only its current finding.

Each finding question now carries its own STAR. Triage displays that STAR while its question is active, uses the finding label as the title, and returns to the card-wide context on Review. The shared autorules question builder adds the field for transcript, rule and Etsy ads audits and Upwork analysis. Caller review and supplier-prune questions remain unchanged.

`finding_question_keeps_its_own_star_and_a_malformed_one_makes_no_card` covers ingest, serialization and malformed STAR rejection. The new card-content and finding-question tests verify question-specific Situation, Task, Action and Result, the label title, Review, and scroll reset. The autorules audit, batch-finding and Upwork-analysis suites passed 37 tests. Triage passed 345 Rust tests and 99 Node tests, both JavaScript syntax checks, release build and smoke. The scratch daemon accepted the real 2026-11-11 Upwork-analysis findings. Chrome at 600x600, 1440x900 and 390x844 showed one finding per screen; Skip advanced through the questions without dispatching.

Triage commit `9fa4e2d` is pushed to GitHub `master`. Autorules commits `00a31b1`, `3d71d73` and `7fe881d` are pushed to Forgejo `main`. The installed `autorules-report` matches the source. `verify-static.sh` is still running. The live triage binary came from another session's uncommitted `src/server.rs` model-role change, so deploy remains blocked until the working tree is clean or the live binary matches the new release.
## Goal launches name the brief by path (2026-11-11)

Answering the "Rule audit 2026-11-11, 3 findings" card returned HTTP 422 `command too long`. tmux rejects client commands past about 16 KiB, and `omp_command` had put the whole brief in the `--goal` argument. The same error affected a caller-review batch.

Goal objectives now carry the brief's first non-empty line, capped at 120 characters, and its path, followed by an instruction to read the full brief. The path keeps `omp::dispatch_audit` working. The command stays short regardless of brief size. `send_literal` now sends UTF-8-safe 8 KiB chunks.

The old binary returned 422 for a 24 KB finding. The new binary returned 200 and opened an isolated tmux pane with a 157-byte `omp --goal` command naming the saved brief; no finding body reached tmux. The three focused regression tests passed. All 339 Rust tests, 89 Node tests, both JavaScript syntax checks and `tests/smoke.sh` passed. `diff --check` passed. Commit `208d6102abaa8f5c0c60fc817b4ea92b53cee69e` is on GitHub `master`. The deployed and release binaries share SHA-256 `9ec93518418cf2160df75b194cca0d91add89d44d97def95cfa34cb2e4e7352c`; `triage.service` is active with its personal flags, and `/v1/queue` returns 200. Findings 1 and 2 were skipped. The two specified Rishav drafts were retired. No message was sent.
## Other did nothing on finding questions in a tab older than the daemon (2026-11-11)

The finding card's Other button did nothing because Nick's tab still ran older inbox code. Its handler returned early for findings. The daemon had already deployed the fix, but the tab never reloaded.

The queue now carries the inbox shell ETag. A different ETag makes the page reload unless a dialog is open, an action is running, or typed text would disappear. The service worker cache is `triage-shell-v10`. The browser check now expects Other on finding questions and none on plain findings.

The three shell-reload tests and finding-Other interaction passed. Removing the reload guard failed all three shell tests, including the stale-shell assertion `[3, 0]` instead of `[2, 1]`. The restored guard passed all three. All 339 Rust tests and 93 Node tests passed. The smoke script passed. Chrome showed Connected and a rendered deck at 600×600 with no console errors. The deployed and release binaries share SHA-256 `ac8d31d65d67202f239b272bfd5aa58c35be4b5b84f834e6f2e1f55595f71803`. Live `app.js` matches the worktree. `/v1/queue` shell matches the `/app.js` ETag `W/"c6190962af7df96f"`. The service is active with its original ExecStart. Commit `a1a2add3936245b06ec2c8c3cad70232aa733bfd` is on `origin/master`. Tabs opened before this deploy need one manual reload.

## Start closes the New session sheet before the daemon answers (2026-11-11)

The New session sheet held itself open on `POST /v1/sessions` until the launch finished. That request covers the whole launch. A slow host kept the sheet on `Starting…` and then left the bridge's error in the sheet. `triage.service` logged the repro at 09:47:19 with `POST /v1/sessions -> 400 dsh bridge unreachable: timeout: global`, after the action client had waited out its 30-second timeout. Under load a dsh launch became a 30-second wait on the sheet.

Start now hands the launch to the daemon and closes the sheet at once. `toast` takes a `keep` flag and returns its element. A `Starting…` toast then stays up until the daemon answers. Success replaces it with `Started · <pane>` (or `Started a dsh session.`). A failure puts the message in a toast and reopens the sheet with its prompt back, unless another dialog is open or a newer draft sits in the box. The README's launch and toast paragraphs describe the new behavior.

A scratch daemon whose dsh bridge pointed at a blackholed address reproduced the real failure with `dsh bridge unreachable: timeout: global` after 30.0 s. In Chrome, the sheet closed 3 ms after Start. The `Starting…` toast stayed up and History opened while the launch still ran. The inbox never waited on the host. When the request timed out, the sheet reopened with the prompt restored and the error in its hint. The three tests in `tests/compose-start.test.js` cover the instant close, the prompt restore and the open-dialog case. Reverting `submitCompose` alone failed all three. All 339 Rust tests, 96 Node tests, both JavaScript syntax checks and `tests/smoke.sh` passed. Chrome showed Connected with no console errors at 1440x900 and at 390x844. Commit `bda4b8d` is on GitHub `master`, merged with the main checkout's launch work in `9ac53bb`.

## A slow dsh launch is adopted, never repeated (2026-11-11)

Nick saw two dsh sessions running the same question 40 seconds apart. `triage.service` logged the cause at 09:47:19: `POST /v1/sessions -> 400 dsh bridge unreachable: timeout: global`, after its 30-second action timeout. The bridge had created the session at 09:46:40 and was still starting the goal when triage gave up; dsh-host finished the launch 40 seconds later, and its log names both sessions. The retry, one second after the error, wrote a byte-identical brief into a second session. dsh-host runs a launch to the end after its caller hangs up (`context.WithoutCancel`), so the session triage called failed was working all along.

A dsh launch now has its own `LAUNCH_TIMEOUT` of 120 seconds, apart from the 30-second card action timeout. When a launch times out, it adopts the session it asked for: it lists the host's sessions before starting and, after the error, polls that list for up to 30 seconds for a new session whose title is the one it sent. The card then records `dsh:<sid>` instead of an error, and no retry is invited. A launch the bridge itself refuses names the session it created in its 502 answer; triage archives that session before returning the error, so the retry cannot leave a duplicate behind it either. Only a launch with no `sessionId` in its body does that, because a failed plan launch into a session the card already had names that session too, and archiving it would take the user's session away. The New session sheet also disables Start before reading an attached image, which closes the window where a second submit during that read started the same session twice.

The adoption test fails if `adopt_started` answers an error on a timeout message, and the archive test found no `/v1/archive` post until `Client::launch` archived the session named in the refusal. A plan launch into an existing session that fails archives nothing; it archived that session until the guard on `sessionId`. The double-submit test sent two requests before the button was disabled ahead of the image read, and one after. Live on the deployed binary: a scratch daemon and a fake bridge that never answers `/v1/launch` but lists the session it received; `POST /v1/sessions` returned 200 `{"ok":true,"pane":"dsh:session-slow"}` after the two-minute launch timeout, with exactly one launch post. A second fake bridge answered 502 with `sessionId: session-slow`: the daemon returned 400 with the bridge's message, posted one launch and one `/v1/archive` for that session, so the retry has nothing to duplicate. The timeout without adoption is the 400 in the log above. In Chrome at 1440x900 and at 390x844 the inbox rendered and the New session sheet opened; a Start with an attached image posted one `/v1/sessions` request and closed the sheet. All 334 Rust tests, 97 Node tests, both JavaScript syntax checks, `cargo clippy` with no warning in the changed code, and `tests/smoke.sh` passed. Commits `9ac53bb`, `f52ca98` and `d6e0313` are on GitHub `master`. The deployed and release binaries share SHA-256 `b8ad28d507ca8aebba5025cb9ab10a5735a0382bd5dd79e298bb70ec091377a5`; `triage.service` is active with its original ExecStart, `/v1/queue` returns 200, the shell ETag is `W/"a72a387aa3824d5d"` and matches `/app.js`, and the served script carries the submit guard.

## The inbox no longer notifies anyone (2026-11-11)

Nick: "traige remove all notifiaciton upon submission. no need. remove all notific actions". The daemon popped a `notify-send` desktop notification and sent a Web Push to every subscribed device for each queued card, and the inbox carried a Notifications sheet with Turn on, Turn off, Send test and a priority level.

All of it is gone. `src/push.rs`, the VAPID key, the `push_subscriptions` and `push_vapid` tables, the four `/v1/push` routes, `--no-notify`, the bell and its sheet, the service worker's push and notificationclick handlers, and the Node tests that covered them are removed. `triage serve` notifies nothing on ingest, on the pane tracker's new cards or on a failed launch. An existing database drops the two push tables on open. The service worker cache is `triage-shell-v11`, so a tab that still runs the old worker drops the push handler on its next load. The header-fit assertions from the notify browser check stay as the `header` scenario.

The `notify` browser check became `header`, which kept only the header assertions, so the header still has a regression check without the bell. All 352 Rust tests, 99 Node tests, both JavaScript syntax checks and `tests/smoke.sh` passed. In Chrome at 1440x900 and at 390x844 the header showed no bell and `header` passed on both; the mobile layout hides the keyboard button by design.

Commit `2eb305f` is on GitHub `master`. The deployed and release binaries share SHA-256 `3755c94a302dac320ff4d6a472d0d4da913b371636ce3761e735c1fff461b536`, `triage.service` restarted at 18:59:50 with its original ExecStart, `/v1/queue` answers 200, `/v1/push` answers 404, the shell ETag `W/"6e191223997a4ffc"` matches `/app.js`, and the live database holds only `events`.

## A closed dsh card no longer comes back (2026-11-11)

Nick: "there is bug in triage dsh at least where i do acknowelge & close or maybe even more it goes away and then comes back and i have to do. it agian. fix"

Acknowledge & close on a dsh card archives its session. dsh closes an archive with a notice, a turn start, and a blocked turn end. The tracker found that new turn end, had no reply for it, and reused the session's previous reply, so the same report queued again under a new card id. The live database shows it: `done:dsh:session-8a18eea7-8b09-4914-80a5-90f0feeac9fb:655` was closed at 19:41:55.512 and `:660` was created 0.9 s later with the same title and body; that session's log has seq 657 recording the archive notice, seq 658 `turn/start`, and seq 660 `turn/end` with reason `blocked`. Sessions `49b336fd` and `56f6fb6f` repeat the pattern. A daemon restart also brought the closed card back, because the poll memo reset and the archived blocked turn was then the newest one.

A turn that wrote no assistant message of its own now earns no report card unless it failed; an error still keeps its `Stopped with error` card. The turn is marked reported, so later polls and a fresh tracker skip it. The rule lives in `report_card`, so it covers every dsh card whose close or web-UI archive ends a turn this way, not just report cards.

One new Rust test closes a report card, appends the blocked turn, and asserts no card returns, then reads the session from a fresh tracker for the restart case. All 346 Rust tests, 103 Node tests, both JavaScript syntax checks and `tests/smoke.sh` passed. Commit `7f56656` is on GitHub `master`. The deployed and release binaries share SHA-256 `bcd5316b9ed69c4176e8fa0679dbdbdbe13e2fb54543af51b2db0826a6bdf76c`; `triage.service` restarted at 20:35:06 with its original ExecStart and `/v1/queue` answers 200.

## A brief never asks for a send, and its report reads as STAR (2026-11-14)

Nick asked why an Envoy session ignored the direction "NEVER ask me to send draft" and said its report was too obtuse to follow. The session is dsh `session-59c00827`, brief `triage-brief-6f8c60ac-ec9d-4109-8d7c-17e618da1110`. It read the direction at 12:14 and still closed with `Recommended action: none, sending is yours, open it with M-x notmuch-search RET tag:draft and press E`.

Three durable texts pointed at that closer. The email-draft report template ordered a "How to open in Emacs" step that ended `press E`. Triage's report contract required a `Recommended action:` line while forbidding the session from taking the step. The send became the recommendation. `APPEND_SYSTEM.md` said a send requested in a brief was authorized. The brief's direction sat under five sections with no statement that it outranked them. The skill's template won.

The report contract now asks for caveman STAR, one short sentence per label: `S:` the situation the card described, `T:` the task the brief set, `A:` what the session changed, and `R:` the outcome with the evidence for it. The `Recommended action:` line stays last for the card's action. The contract forbids asking for, suggesting or inviting a send in the report and forbids telling the user how to open or send a draft. Every brief now has a section headed Direction from the user (overrides the action and any skill). The contract repeats that precedence. `headline_of` titles a STAR card from its `R:` line. The inbox then shows the outcome instead of the `S:` label.

Outside triage: `~/.agents/skills/email-draft/SKILL.md` carries the same precedence rule, `procedures/11-report.md` dropped the open-and-press step and now names where the draft sits, `~/.omp/agent/AGENTS.md` carries the standing rule for every harness, and `APPEND_SYSTEM.md` no longer lets a brief authorize a send.

Test `cards::tests::briefs_forbid_asking_for_a_send_and_shape_the_report_as_star` covers both defects: it asserts the STAR labels, the no-send clause and the precedence sentence in the contract and the direction heading in a dispatch brief. It also asserts the `R:`-line title. All 352 Rust tests, 128 Node tests, both JavaScript syntax checks and `tests/smoke.sh` passed. The release binary and `~/.local/bin/triage` share SHA-256 `9df4f81fe1230f4025ff9a19d08eae8d01f901ebde6864dd2d6bef6b84065605`, the deployed binary carries the new contract, and `triage.service` restarted at 12:39:15 with its original ExecStart and `/v1/queue` answering 200.
## Work reports require the full requested scope (2026-11-16)

The report contract called shipped work `complete` without requiring the session to finish the requested outcome. It invited recommendations for changes the session guessed it could not make. A completed slice could then read as `complete` while the card hid its open action.

Act briefs now require every requested part and environment in one run. They tell sessions to continue past the first working slice and make normal calls when an edit requires approval. The completion contract defines `complete` as the whole requested outcome shipped. Recommendations cover investigation findings or decisions Nick must approve. A non-investigation `complete` report with an open recommendation becomes a warning `StepOpen` card. Its Action field shows the recommendation. Investigations keep evidence-backed recommendations and Complete status.

New tests cover Act, Investigate, free-text and report-request contracts. Card tests cover open recommendations in Act and DSH reports, plus reports carried across background wake. They check that non-investigation `complete` reports with open actions become `StepOpen`. They also check that `Recommended action: none` stays Complete. `cargo test --release` passes 373 tests. Both JavaScript syntax checks pass. `node --test tests/*.test.js` passes 130 tests. `cargo build && tests/smoke.sh` passes. `cargo clippy --release` reports the existing 36 warnings.

The probe report ended `ENVOY_STATUS: complete` and `Recommended action: none`. Its card read Complete with an empty Action field. SHA-256 for the release binary and `~/.local/bin/triage` matches `2fae96f6be9d4c66285fa83dbe423a381b3d23e427d75c8bae316fd99fa637f3`. `triage.service` restarted with its existing `ExecStart`. `/v1/queue` returned successfully. Cleanup closed the probe card and removed its `/tmp` directory.


## A dsh session is named from its brief (2026-11-16)

Nick said a dsh session title of the kind this inbox produced was bad. Naming has to understand what the session is about. It also has to stay short. This session's row read `DIRECTION FROM THE USER`, the heading of the first line of the text he typed. A goal launch only creates a goal. dsh's own title model had no user message to name from. Triage pinned the first line of the task, cut at 60 characters.

Triage now asks the host one judge question with the brief as its text, then pins the answer. `src/dsh.rs` gains `ask` and `AskReply`. `src/cards/dsh_track.rs` carries the question, the name cleanup, the route choice and the fallback. The route is the first direct flash model in the catalog. A fallback chain costs seconds that a three-word name does not need. The ask runs in the `autorules` workspace, which the tracker skips. The session that answered is archived. A host that is down, slow or out of models leaves the brief's own task line, cut at 60 characters, which is what triage pinned before.

Live, a goal launch of the direction `the login page redirects to a blank screen after a password reset` pinned `Fix blank login redirect` in 1.6 seconds. `dsh-launch name` on this session's brief printed `Refine session titles` in 1.1 seconds, from the same question.

Tests cover the pinned model name, the ask body, the route choice, the archive of the answering session and the fallback. `cargo test --release` passes 365 tests. The five integration suites pass. `cargo clippy --all-targets` reports the warnings it reported before. The naming ask runs on its own client and its own timeout. A busy host cannot hold a launch for the two minutes a launch gets. `README.md` describes the naming step. The release binary and `~/.local/bin/triage` share SHA-256 `59dc8e64fa2b2f66b3953eafa003f0db4ef749461b9ad622e87f64b8df114df2`. `triage.service` restarted on its existing `ExecStart`.

## ompsdk spike results (2026-11-23)

The spike ran the five probes from the build plan against omp 19.1.1 (`omp acp`) and passed all five. The throwaway driver in Go was deleted afterward.

Memory (probe 1): 8 sessions with real history, resumed by `session/resume` in one `omp acp` process, used 337,556 kB PSS. The same 8 sessions in 8 `omp --resume` tmux panes used 2,044,960 kB PSS. The engine uses about 16% of the panes' memory, well under the half the gate required. Two of the 10 copies did not restore: `session/resume` answered `Could not restore model` for a model that no longer resolves (`bedrock-mantle-anthropic/anthropic.claude-fable-5`, `google-antigravity/claude-opus-4-6`). The client must treat a resume error as a cut session, which the plan already does.

Resume in CLI (probe 2): `omp --resume=<copy> 'Reply with the word ok.'` grew the same file from 194,680 to 196,300 bytes and kept the session id. The pane then showed a 404 for the copy's last model, `openai.gpt-5.6-sol`. The continuation itself worked; the model is what failed.

Mid-turn model switch (probe 3): in plan mode the first plan proposal arrived as a form elicitation with `enum ["Approve and execute","Refine plan"]`. Setting `model` to `amazon-bedrock-luna-oregon/global.openai.gpt-6-luna` and `thinking` to `medium` before the approval put every assistant message after approval on that provider and model in the JSONL. Plan mode itself moved the session to the plan role's model before the first turn.

Two sessions (probe 4): two `session/new` in one `omp acp --approval-mode yolo --auto-approve` process, on two models, prompted concurrently. Each reply named its own directory and each JSONL recorded its own model.

Cancel (probe 5): `session/cancel` during a `sleep 60` bash call returned the prompt with `stopReason: cancelled` after 1.6 ms.

The build proceeds on option A as written. No contingency was needed.

## acp engine live checks (2026-11-23)

- Open in CLI refused every session with "session is held by another omp". `lease_held` treated `"held":[]` as held, because any non-null value counted. `acp_track::held_by` now checks that the requested session id is in `held`. Test: `lease_report_holds_only_the_session_it_names`.
- Form asks had no answer path. `questions()` read only `q<N>` keys, so an HTML form's radio group (`choice`) produced a card with `options: []` and `answerable: false`. It now reads every property except `<name>__other`, with `q<N>` first. Test: `form_fields_read_as_answerable_questions`.
- Live, on the acp engine through `ompsdk`: a launch ran its turn and wrote a `done:acp:` report card. Open in CLI opened `omp --resume=<transcript>` in tmux session `random`. A waiting ask card survived a `triage.service` restart.
- Live, Chrome at `http://127.0.0.1:7340/`: answered the acp form ask with `Hi`. `/tmp/ompsdk-live/ask3/hello.txt` contains `Hi`, and its `done:acp:` report card entered the queue. At 600x600 and 1280x900 the report dock showed Open in CLI and Acknowledge & close, with no Peek or Jump; the session sheet showed Engine `acp`.
- `cargo clippy --release -- -D warnings` initially found 36 lint errors. The final tree fixes them, and clippy passes with warnings denied.
- `ompsdk` fix in the same run: a connected client's next request after an idle stop failed with "pool is not running". See the ompsdk worklog.
- Plan into on acp approved its first plan and switched from Haiku to Luna. `/tmp/ompsdk-live/pi/plan-into.txt` contains `done`, the acp model catalog returned 180 entries, and Emacs offered Close for an acp card after reloading Triage.
- `src/cards/tests.rs`, `emacs/triage-card.el`, `emacs/test/triage-card-test.el` and `README.md` now cover acp report requests, card actions, Engine `acp`, its models and socket, and the `/cli` route.
- The full gate passed on the final committed source tree: 419 Rust tests across six suites, 136 Node tests, both UI `node --check` commands, `tests/smoke.sh`, clippy with warnings denied and 76 ERT tests with checkdoc.
- `master` went to `origin/master` with the engine rename on top, after the full gate passed on that tree.

## Engine renamed from acp to ompsdk (2026-11-23)

- Nick asked for one engine name everywhere. Autorules already used `ompsdk`, so triage's `acp` engine became `ompsdk` with no alias: `--engine ompsdk`, `--ompsdk-socket`, `/v1/models?engine=ompsdk`, card ids `done:ompsdk:`, source `ompsdk://session/<id>`, panes `ompsdk:<id>` and state file `ompsdk-sessions.json`. Modules moved to `src/ompsdk.rs` and `src/cards/ompsdk_track.rs`. "ACP" stays only where it names the wire protocol or `omp acp`.
- The Engine choice key for `ompsdk` is `O`, because `omp` already takes `o`. `tests/emacs-keys.test.js`, `triage-card-test.el` and `triage-launch-test-engine-takes-one-key` expect `d o D O`.
- The old `acp-sessions.json` held only two finished test sessions, and I deleted it. The queue held no acp cards.
- The README's ompsdk section now says why the engine exists: a tmux omp session is its own process holding a few hundred megabytes, while ompsdk sessions share one process per pool.
- The full gate passed: 419 Rust tests, 136 Node tests, both `node --check` commands, `tests/smoke.sh`, clippy with warnings denied and 76 ERT tests after the launch-test key fix.

## ompsdk pool wedge, false resumes and plan-into cards (2026-11-24)

- Brief 33ad254c reported two problems. A launch failed with `session/new timed out`, and a Plan into + Fix dispatch kept showing a plan card Nick never asked for. Both had one cause. From 09:46 the triage pool's `omp acp` child answered no request. It grew to 26 GB RSS and 50 GB swap.
- strace showed the root cause. omp 19.1.1's bash tool polls its shell trace every 80 ms while `display.shellVisualization` is on, the default. The ACP mapper sends each snapshot, about 3.4 MB, as a `tool_call_update`. A 1500 s `sleep 0.05` watch loop in the goimap session queued frames faster than stdout drained. Frames read at 10:20 had been produced at 09:53, and control replies sat behind them.
- Triage made it worse. `tend` cut every turn still running after 30 polls and resumed it about once a minute. Every long turn in the pool got a `session/resume`, and each timed-out call held the poll for 30 s.
- The unwanted plan card came from a late reply. The `set_config_option` reply for the plan-into approval arrived after triage's 30 s timeout, and `answer_or_card` fell back to a card at once. The model change had applied, but the approval answer was never sent.
- ompsdk was not cheaper here because every session shares one child's event loop and heap. One session's heavy tool output stalls and bloats the whole pool, while tmux omp sessions are separate processes.
- ompsdk 695694b adds `deploy/omp-acp.yml`, which sets `display.shellVisualization: false` through `PI_CONFIG_FILES` for both pools. A watchdog restarts a child whose non-prompt request waits past `stuck_seconds` (120) or whose RSS plus swap passes `max_memory_mb` (16384). The restart drops the owning clients so they reconnect. A sweeper closes durable sessions left unowned for `idle_minutes`. I installed it, added the env lines to the live `~/.config/ompsdk/pools.toml` and restarted `ompsdkd.service`. The new child carries `PI_CONFIG_FILES`.
- In triage, a turn the daemon reports as running is never cut. A failed plan-into approval retries every 30 s and shows a card only after five failures. A turn a restart aborted gets "Continue where you stopped." up to five times instead of retiring with no card, which is what happened to `01a20e0b` and `01a20e1b` at the 10:52 restart. A `session/new` reply that arrives after its timeout closes the session. `launch_new` closes a session it cannot track. Resume, close, Open in CLI and revive keep `loaded` in step with the daemon. Dispatch routes by the chosen engine, and a pending ompsdk finding launch is recovered instead of relaunched. Emacs says "Answer in the CLI" for ompsdk prompts.
- New tests are `ompsdk_long_running_turn_is_never_resumed`, `ompsdk_plan_into_retries_a_failed_approval_without_a_card`, `ompsdk_aborted_turn_is_continued_before_it_retires` and `late_session_new_reply_closes_the_abandoned_session`. ompsdk adds `unanswered_request_restarts_the_child_and_drops_its_owners`, `child_over_max_memory_is_restarted` and `unowned_durable_session_is_closed_after_idle_minutes`.
- I left three gaps. The poll still holds the tracker lock across ompsdk calls, now bounded by the watchdog. The missing-report chase skips ompsdk cards, but settle's continuations cover the case and no ompsdk card had `report_due`. I did not add a fallback to an omp window when ompsdk cannot open a session, because the watchdog now repairs the pool.

## ompsdk calls queue behind a busy pool (2026-11-24)

- Nick runs one triage pool sized for 100 to 200 sessions. He asked that no limit be so sensitive that it kills real work, and said work can queue.
- `CALL_TIMEOUT` in `src/ompsdk.rs` went from 30 s to 900 s. A resume of a large transcript takes about 5 s, and one pool child answers resumes one after another. Thirty concurrent resumes took 158 s in my measurement. With a 30 s timeout a slow `session/new` or `set_config_option` failed the launch, and `launch_new` then closed the session.
- The 900 s value outlasts the daemon's `stuck_seconds`, now 600. The daemon fails a call on a wedged pool before triage gives up on a slow one.
- `APPROVE_TRIES` went from 5 to 30. A plan-into approval now retries for 15 minutes before its plan becomes a card.
- The ompsdk poll left the pane tracker. `Memo` is now `AppState.ompsdk` with its own mutex, and `serve` runs it in a second one-second loop. Before this the poll held `state.tracker` across ompsdk calls, and a long call would have frozen the tmux and dsh polls.
- ompsdk 41d0d93 raises its own defaults in the same pass. `stuck_seconds` is 600, `max_memory_mb` is all of physical memory and `flood_mb` is 1024. A new `orphan_minutes` of 60 covers ownerless durable sessions.

## ompsdk sessions recover after a restart (2026-11-24)

- Nick asked for two things after the last report. Pooled sessions must come back on their own after a restart, and their state must survive it. Every retry must back off, and triage must never storm the pool.
- `ompsdk-sessions.json` now holds what brings a session back. Each entry records whether its turn was cut, whether it waits parked on a question, whether it still plans, the model an approved plan runs on, and the answers given in its current turn. Every new field has a default, which lets an older file load. omp keeps plan mode and the execution model in memory only. Triage records them for that reason.
- The poll learns of a restart through `_ompsdk/status`. The daemon answers that call itself, which keeps it quick when the pool is wedged. After a new connection or a failed call, the poll asks which sessions the daemon holds and marks the rest cut.
- The poll reopens a cut session with `session/resume`. It sets plan mode and the execution model again and sends "Continue where you stopped." with the brief path and the answers given since the last question. A session whose turn still runs gets no prompt, and neither does one whose turn had ended on its own.
- The poll sends the pool one heavy call per one-second poll. A restart that cuts every session reopens them one per poll.
- A session cut while its ask or plan card was open is parked. The poll reopens it only when the answer comes, and the answer goes out with the cut prompt.
- Answer and Close return at once. An answer whose question is out of reach is stored with the reason "queued for ompsdk", and the poll delivers it. Close resolves the cards, and the poll sends `session/close`.
- Every wait doubles, and `wait_ms` adds up to a quarter more at random.

| What is tried again | First wait | Longest wait | When it stops |
|---|---|---|---|
| Connecting, or reading the state file | 1 s | 60 s | It keeps trying |
| A call for one session that the daemon failed | 5 s | 10 min | It keeps trying |
| A plan-into approval | 5 s | 10 min | A plan card after 8 failures |
| A revive within 30 minutes of the last one | 1 min | 30 min | A card after 5 revives in a row |
| Launch, dispatch, Request final report, Open in CLI | 2 s | 60 s | An error after 15 minutes |

- Only an error from the daemon or the connection is tried again (`ompsdk::transient`). An error from omp itself stops the session with a "Stopped" card. The session stays tracked, and a brief dispatched to that card continues it. This replaces the rule that closed a session without a card after five continues.
- ompsdk 0215423 adds `held` to the resume reply and makes `ompsdk run` resume a cut turn. Its worklog has the detail.
- New tests are `ompsdk_pool_restart_revives_a_running_session`, `ompsdk_pool_restart_parks_a_waiting_session_until_its_question_is_answered`, `ompsdk_pool_restart_puts_a_planning_session_back_in_plan_mode`, `ompsdk_answer_given_before_the_poll_bound_the_session_reaches_its_question`, `ompsdk_close_returns_at_once_and_the_poll_releases_the_session_after_a_wait`, `ompsdk_poll_reopens_one_cut_session_a_poll`, `ompsdk_launch_tries_again_after_the_pool_restarts_under_it`, `ompsdk_session_that_cannot_reopen_stops_with_a_card` and `ompsdk_waits_double_up_to_the_longest_with_at_most_a_quarter_added`. `ompsdk_turn_cut_again_and_again_waits_longer_then_stops_with_a_card` replaces the old aborted-turn test.
- I checked it live on a second daemon and a second triage with their own socket, port and database, which left the real pool alone. They ran omp 19.1.1 with Haiku.
  - I killed the pool child under a turn that ran `sleep 100`. The poll marked the session cut 3 seconds later and revived it 2 seconds after that.
  - I restarted the daemon. The same session was revived after a 73-second wait, the one-minute wait for a second cut plus its random part. A planning session with its plan card open stayed parked and sent no resume. Approving the plan returned in 2 ms. The poll revived the session about 5 seconds later. The session then wrote its file.
  - I restarted triage under the running turn. The turn kept running, triage owned the session again within 2 seconds, and the count of cuts stayed the same.
  - The first session finished its sleep, wrote its file and got its report card. The poll then closed it.
- Nick then told me to restart the real daemon and continue what it cut. I saved the daemon status and the state file first. I restarted `ompsdkd.service` at 13:49:18 under three sessions that were about 8,000 seconds into their turns.
  - The new daemon was up at 13:49:20 on the 0215423 binary. Triage logged one refused connection.
  - The sessions got "Continue where you stopped." at 13:49:25, 13:49:27 and 13:49:28. Their transcripts were between 17 and 32 MB. Each made its next tool call within 5 seconds and kept working.
  - Each session shows one cut. One of them found its background job gone and went on with other calls.
- One limit stays. The poll reopens one session a second at best, which is the pace the real restart showed. The last pass measured about 5 seconds for each large session in a loaded pool. By those two figures 200 running sessions take between 4 and 17 minutes to all be back, which is an estimate. Triage now does that unattended and in order, and a parked session costs the pool nothing.
- The full gate passed on the final tree. It ran 440 Rust tests, 138 Node tests, both `node --check` commands, `tests/smoke.sh`, clippy with warnings denied and 77 ERT tests.

## ompsdk is the default engine (2026-11-24)

- Nick asked for ompsdk as triage's default engine.
- `triage serve` now launches on ompsdk when `--engine` is absent. `--engine omp` and `--engine dsh` still choose the other two engines. The README states the new default.
- The live unit has passed `--engine ompsdk` since 2026-11-23, and `/v1/models` already answered `ompsdk`. That choice lived only in a hand-edited unit file. The built-in default now covers an install from `deploy/triage.service`.
- `Engine::default()` stays omp. The unit tests build their launches from `Launch::default()`, and the daemon never reads it.
- A sheet still opens on another engine in these cases, which are intended. A card from an omp pane opens on omp and a dsh card on dsh, which lets the brief continue in that session. A sheet keeps the engine last picked until the client restarts. The Emacs commands `triage-delegate-omp` and `triage-delegate-dsh` name their engine.
- Nick's running Emacs had dsh as the last Dispatch engine. I set `triage-launch--last-dispatch-engine` back to nil, which shows Default.
- The first ERT run under the new default started a real session in the live triage pool. `triage-daemon-test-failed-dispatch-returns-card` dispatched on the daemon's default. Its scratch daemon had no `XDG_RUNTIME_DIR` and fell back to the real socket. The session only read files while it looked for its brief. I closed it over the socket after about a minute and removed its transcript.
- The ERT harness now starts every scratch daemon on an `--ompsdk-socket` path inside its temporary directory. That test now names omp. A scratch daemon can no longer reach the live pool.
- The full gate passed on the final tree. The pool listed the same sessions before and after it.
## ompsdk defaults to Plan into (2026-11-24)

- Nick asked for triage launches on ompsdk to default to Plan into, while omp and dsh retain Goal.
- `Engine::default_mode()` now supplies the mode when a request omits it. `/v1/models` publishes that mode, and web and Emacs sheets keep an unpicked mode unset so changing engines updates the displayed and submitted default. Explicit mode choices remain selected.
- Finding answers, card dispatches, new sessions and context launches resolve their defaults against the selected engine. Plan-into validation also checks the resolved mode, including an omitted mode on ompsdk.
- Rust tests cover the engine catalog defaults, omitted session modes and omitted dispatch mode. Node tests cover catalog changes and explicit choices. Emacs tests cover catalog mode and null submission for an unpicked mode.
- The service was rebuilt and restarted with the existing personal `ExecStart` flags preserved. The live API reports `plan-into` for ompsdk and `goal` for omp and dsh. Desktop and mobile Chrome showed Engine Default ompsdk with Plan into selected.

## Magpie DeepSeek group in triage (2026-11-28)

- Nick asked to expose omp model `magpie/group/deepseek-v4.1-flash` in triage.
- `parse_catalog` used exact selector equality. It dropped rows admitted by omp entry `magpie/**`. `enabled_filter` now applies case-insensitive `*`, `?` and `[...]` globs to provider selectors and bare model IDs. It strips a trailing thinking level before matching. `src/ompsdk.rs` exposes its existing level splitter.
- Live `/v1/models` lists 12 magpie groups, including `DeepSeek V4.1 Flash (magpie)`. All 174 catalog rows match omp ACP `get_available_models`. The session sheet showed the DeepSeek row at desktop and 600x600.
- `parse_catalog_admits_rows_matched_by_enabled_globs` failed with exact equality and passed with glob matching.
- The full gate passed with 363 Rust tests, 136 Node tests and 77 ERT tests. Both Node syntax checks, `tests/smoke.sh`, release clippy and Emacs checkdoc passed too.

## Emacs launches return at once (2026-11-29)

- Nick reported that sending a new session from Emacs triage was still not instant, and asked that the heavy work stay on the server so the Emacs send never blocks.
- The daemon already launched inside `spawn_blocking` and answered `202 {"starting":true}` after its two-second grace. Emacs held the sheet open until `POST /v1/sessions` answered, blocking the next sheet, and `triage-launch--load-tmux-sessions` ran a synchronous `GET /v1/tmux-sessions` each time a sheet opened.
- `emacs/triage-launch.el` now renames the submitted sheet to a hidden name, closes its window, and reports the result in the echo area, as `startSession` in `ui/app.js` does. Success kills the hidden sheet. A failure renames it back and shows it with its text and options. The tmux lists load asynchronously and redraw the sheet when they arrive. The in-flight flag `triage-launch--starting`, `triage-launch--starting-p` and their four wait errors are gone, and `emacs/triage-context.el` loses its guard. A hidden sheet cannot be resubmitted, so duplicate launches stay impossible.
- `triage-launch-test-submit-hides-the-sheet-before-the-daemon-answers` and `triage-launch-test-new-session-opens-without-waiting-for-the-daemon` fail on `4569f3f` and pass on the new tree. `triage-context-test-starting-launch-stops-context-capture` covers a flag that no longer exists, so it is gone, and `triage-daemon-test-compose-repairs-invalid-mode` now waits on the launch status alone and checks the restored body.
- The full gate passed on the final tree. It ran 363 Rust tests, 136 Node tests, both `node --check` commands, `tests/smoke.sh`, release clippy and 77 ERT tests with checkdoc.
- In the live daemon `triage-new-session` made no synchronous request and took 4 ms. A real submit to ompsdk took 1 ms, left its canonical buffer name free, and the echo area read `Starting the session.` Its probe session reported, and Acknowledge & close retired the card.
- `README.md` states the new launch behavior.

## Keep arriving triage cards below the shown card (2026-11-29)

- Nick closed another card at 08:18:09.550, then skipped the hire answer at 08:18:09.941, 391 ms later. The answer had arrived at 08:04:16.
- `ui/app.js` preserves existing order and places each arrival at position five or later, at least four positions below the shown card. The shown card stays in place.
- After a local advance, the 500 ms web guard blocks a different action while repeated Acknowledge, Skip, and Later remain available. Emacs uses the same arrival rule and guards local advances and remote removals.
- `tests/arrival-depth.test.js` replaces `tests/priority-top.test.js` and covers arrival depth. `tests/optimistic-action.test.js` covers the web guard. The existing contexts in `tests/custom-answer.test.js`, `tests/finding-questions.test.js`, `tests/multi-question-ask.test.js`, `tests/plan-mode.test.js`, `tests/remote-handled.test.js`, and `tests/session-sheet.test.js` now provide the guard helper.
- `emacs/test/triage-inbox-test.el` and `emacs/test/triage-daemon-test.el` cover arrival depth, repeat actions, and the close-then-skip guard. The arrival-depth cases failed on the old source and passed after the fix.
- `src/cards/tests.rs` uses a nonexistent synthetic PTY id and sets the scratch daemon's waiting state. The old fixture pointed to `/dev/pts/12`, which a host process could reuse and make the transcript crumb stale, leaving no queued card.
- The full gate passed 363 Rust tests, 137 Node tests, both `node --check` commands, release and debug builds, `tests/smoke.sh`, release Clippy, 82 ERT tests, and Emacs checkdoc.
- I pushed commit `4fc7aa3135` to `origin/master`. I installed `target/release/triage`, restarted `triage.service` without changing its `ExecStart` flags, and confirmed live `/app.js` matches `ui/app.js`.
- I compared both Emacs target files with base `4569f3f`, byte-compiled `triage-queue.el` and `triage-inbox.el`, and ran `triage-reload` on the existing Emacs server.
- Chrome checked the scratch service at CSS viewports 1440x900 and 390x844. The desktop probe showed the new urgent card at position five and sent Skip and Later 200 ms apart. The guard blocked Later and accepted two rapid Skip actions. On mobile, the shown card stayed at the top while the queue count updated to five.
- Chrome checked the live inbox at desktop and mobile sizes without taking an action. `README.md` documents the arrival rule and action guard.
- I reopened the current session through Triage's Open in CLI action. History records pane `%523` as the handoff target. That pane now runs `omp` from `/home/magicuser`.

## Plan cards show the whole plan for ompsdk sessions (2026-12-02)

- Nick's card for ompsdk session `01a23852-031f-7574-b204-dbf3dbef8805` showed the first 12 lines of `upwork-apply-speed-plan.md` and a `…`. Nick needed the whole plan on the card.
- omp's ACP side holds the `propose` call open until the review has an answer. Its review message carries the title and the plan's first 12 lines, and the transcript has no `planFilePath` result yet. `plan_body` in `src/cards/ompsdk_track.rs` read `omp::proposes(transcript).pop()`. The card fell back to the preview or showed an earlier answered plan. 91 of 103 stored ompsdk plan cards ended in `…`. Session `01a23571-739e-71e7-9c20-10837ded283d` showed `registry-5k-dns-timeout-plan.md` while it was reviewing `dns-timeout-budget-plan.md`.
- `plan_body(sid, message)` now reads the review message, finds the markdown files in the session's `local/` directory, and returns the one whose first 12 lines equal the preview. It tries the title's `<slug>-plan.md` first and the others newest first. A missing transcript, directory or match keeps the old fallback to the message.
- `ompsdk_plan_card_shows_the_whole_plan_under_review` in `src/cards/tests.rs` failed with the fix reverted, showing the earlier `old-plan.md`, and passed with the fix. The live ompsdk Plan probe's card body was byte-identical to its `local/triage-live-check-plan.md`, all 30 lines. Chrome at 600x600 showed `Line 30.` after Show more, and the 1440x900 snapshot showed it too.
- The full gate passed on the final tree. `cargo test --release` ran 361 unit tests and 9 integration tests, `node --test tests/*.test.js` ran 140, both `node --check` commands passed, `tests/smoke.sh` exited 0, release Clippy was clean, and `make -C emacs check` passed 86 ERT tests plus checkdoc. One earlier parallel run flaked on a 5 s server test timeout and a smoke temp-dir cleanup. Each passed alone and in the full rerun.
- Commits `8749cc2` and `43bfed3` are on `origin/master`. I installed `target/release/triage`, restarted `triage.service` with its `ExecStart` flags unchanged, and kept the previous binary at `/tmp/triage.prev-ompsdk-plan-body`. `README.md` documents the ompsdk plan body rule.
- Nick's original plan is at `/home/magicuser/.omp/agent/sessions/-/2026-12-02T19-53-48-575Z_01a23852-031f-7574-b204-dbf3dbef8805/local/upwork-apply-speed-plan.md`, with a copy at `/tmp/upwork-apply-speed-plan.md`. Nick used Open in CLI on his card before the fix, and the resumed session had left plan mode. Its second `propose` failed with `No plan is awaiting approval`.

## Emacs 31 drew the deck into the New session sheet (2026-12-05)

- Nick's Mac Emacs showed the empty deck under `──── Prompt ────` in `*triage new session*`, and Fedora Emacs did not. The Mac runs Homebrew `emacs-plus@31` (Emacs 31.1) and Fedora runs Emacs 30.2. `~/.emacs` and the client files the bug touches were identical on both.
- Emacs 31 runs a buffer-local `window-buffer-change-functions` hook in its own buffer for the buffer a window leaves as well as the buffer it shows. `triage-inbox-mode` put `triage-inbox--resized` on that hook. When the sheet took the deck's window the deck erased the sheet and drew itself there. `triage-render-setup-view` put `triage-render--fit-window` on that hook for every view. A view set its margins on the next buffer.
- A `tmux` probe of `emacs -nw -Q` logged `(resized "*triage*" "*triage new session*")` and `(render "*triage new session*")` on Emacs 31.1 and nothing after the sheet opened on Emacs 30.2.
- The views now keep only the buffer-local `window-size-change-functions` hook, which also runs when a window takes the buffer and runs only for windows that show it. Commit `a6893d7` is on `origin/master`.
- `triage-inbox-test-buffer-taking-the-deck-window-keeps-its-text` and `triage-inbox-test-buffer-taking-a-view-window-gets-no-margins` replay the Emacs 31 hook order. Both failed with the fix reverted and pass with it. Commit `0f402ef` is on `origin/master`.
- I copied both files into the Fedora checkout and, with `scp -p`, into the Mac's Syncthing copy. I loaded them into both Emacs daemons, stripped the old hooks from two Fedora buffers and one Mac buffer, and confirmed no live buffer still holds them. The Mac sheet buffer held no leftover deck text.
- After the fix the Emacs 31.1 probe logged no call for the sheet and the sheet held no deck text. In a terminal frame of the Mac daemon `M-x triage-new-session` opened the sheet in the deck's window with an empty prompt. The review clock was paused for the check and restored afterward. The same probe passed on Emacs 30.2.
- The full gate passed on the final tree with 370 Rust unit tests, 8 Rust integration tests, 148 Node tests, both `node --check` commands, `tests/smoke.sh`, release Clippy and 94 ERT tests with checkdoc. The ERT suite also passed on the Mac's Emacs 31.1 with 9 daemon tests skipped.

## Record-only options name the input they read (2026-12-08)

- At 06:49:28 PST Nick chose Refine on Leadflow card `lf-CRM-LEAD-2026-01700-e285c385.v1` with an empty text box and an empty note. Triage recorded the answer as `{"action":"done","option":5,"reason":"recorded"}`, and Leadflow could only post a notice and ask again on card v2.
- A record-only option may now carry `needs`. `"text"` refuses the choice while Your text is blank. `"text_or_note"` refuses it while both Your text and the note are blank. The daemon answers 422 `<label> needs Your text` or `<label> needs Your text or the note` and writes no swipe, and the card stays queued. The web inbox focuses Your text and toasts `Type in Your text before choosing <label>.`. The Emacs client asks for the text and signals the same message when it stays blank. An option without `needs` is never refused.
- Commit `ba4e845` merged as PR 6 (`cbb1071`). PR 8 (`fa87896`) brought the second record-only answer row in the README in line. Leadflow sets `needs` on its options from autorules PR 55 (`852cb022`).
- Reverting the server guard failed `record_only_option_that_needs_text_waits_for_its_input` with 200 where 422 was expected. Reverting the web guard failed `a record-only option that needs text waits for its input and says so`. Reverting the Emacs check failed the Emacs record-only test with `a blank refine posted an answer`. Each passed again after the restore.
- A throwaway daemon on port 7392 answered 422 for Refine with both inputs empty and for the send choice with only a note, and 200 with reason `recorded` for Refine with a note. In Chrome the inbox kept the card and showed both toasts, and `Hi there` in Your text recorded the send choice.
- The gate passed on `f9d1d23` with 389 Rust tests, 178 Node tests, both `node --check` commands, `tests/smoke.sh`, release Clippy and `make -C emacs check`. That tree holds this change with PR 7 (`b4de897`) and PR 9 from other sessions on top. `~/.local/bin/triage` matches a release build of that tree byte for byte.


## Emacs 31 size hook drew the deck into the agenda buffer (2026-12-09)

- Nick reported the Triage screen appearing when he opened Org Agenda. `*Org Agenda(a)*` held the empty deck. `org-agenda-sticky` re-showed that buffer without rebuilding on every `C-c a a`.
- Emacs 31 also runs a view's buffer-local `window-size-change-functions` when a window changes buffer. The view is current, but the window already shows the next buffer. `triage-inbox--resized` switched to `(window-buffer window)` and rendered the deck into `*Org Agenda(a)*` when the width differed. `triage-render--fit-window` set the same window's margins.
- Both functions now return unless the window still shows the current buffer. `triage-inbox--render` refuses to draw outside `triage-inbox-mode`.
- `triage-inbox-test-resize-does-not-draw-into-the-next-buffer` and `triage-render-test-size-hook-skips-a-window-that-left` fail when the old function bodies are restored and pass on the fix.
- `make -C emacs check` passed 89 ERT tests with checkdoc on the Mac's Emacs 31.1. Nine daemon tests skipped without the daemon binary. I killed the corrupted sticky agenda buffer and rebuilt `*Org Agenda(a)*` (Week-agenda W50), then loaded the changed files into the Mac daemon.
- The Fedora checkout carries another session's uncommitted Emacs work. I copied these edits into it but did not commit or deploy a new client.

## Interactive omp report requests (2026-12-15)

The pane watcher queues the reply and leaves the editor alone. A brief or approved plan can leave a report due. A typed question alone cannot. The `r` action still checks the editor before typing. Unattended ompsdk continuation keeps its own rules.

[PR 17](https://github.com/nick-maderight/triage/pull/17) merged at `90db1d4`. The daemon test caught `send-keys` in both fake panes on `c670a69`. The installed release sent nothing across polls or restart. A fresh explicit request sent one prompt and Enter to the target. The release gate passed. `triage.service` kept its `ExecStart`, served the queue and ran the verified binary. The backup binary and its digest are in `/tmp/quiet-omp-rollback.HJMWcJ92/`.

## Acknowledge & close keeps a pane that runs another omp session (2026-12-15)

- Nick reported that Acknowledge & close on an omp card closed the terminal after he had ended that omp session and started a new one in the same pane. `cards::close` called `tmux::kill_pane` on the card's stored pane id without checking what the pane ran. A reloaded History copy and a pane id reused after a tmux server restart reach the same call.
- Ask, plan and unreadable-plan cards now store their transcript path in `refs`, as report cards already did. An unreadable-plan card keeps the plan file first and appends the transcript, because the clients and `Db` read `refs[0]`.
- `pane_runs_session` in `src/cards.rs` allows the kill only when the stored pane still lists `omp`, its breadcrumb names a transcript in the card's `refs`, and `Pane::foreground_writes` in `src/tmux.rs` finds that file open for writing in the pane's foreground process. omp holds its session file open for writing while it runs, as `SESSION_WRITE_FLAGS` in oh-my-pi's `session-storage.ts` shows. The breadcrumb alone cannot decide, because it names the earlier session until the replacement writes its own.
- A card that fails the check gets a plain acknowledgment with no `closed %N` reason, and `Tracker::audit_gone_pane` still reports the replacement session's exit. A card stored before this change has no transcript in `refs` and gets the same plain acknowledgment. A tmux list or kill error still leaves the card queued. ompsdk close, both clients and startup recovery are unchanged.
- [PR 16](https://github.com/nick-maderight/triage/pull/16) merged the fix at `c670a69` and [PR 19](https://github.com/nick-maderight/triage/pull/19) merged the test at `7ed13a2`. `close_acknowledges_a_stale_card_without_killing_the_replacement_omp` failed with three `kill-pane` calls when the guard was reverted and passes with it. `run_in_fake_pane` in `src/cards/tests.rs` makes the child test the fake pane's foreground process on a pty.
- I checked the live inbox in Chrome on disposable panes. In a desktop tab I closed a reloaded copy of session A's card while session B ran in pane `%725`. The tab's own `POST /v1/cards/.../close` returned 200, History recorded no close reason, the pane kept its PID and B answered a follow-up prompt. At 390x844 with touch, Enter on the focused Acknowledge & close button of B's own card `done:%733:20c286cf` returned 200, recorded `closed %733` and removed only that pane.
- `cdt click` on that button under touch emulation returned success, dispatched its events to `HTML` and sent no POST. Another client of the shared inbox closed three probe cards during the runs. A close belongs to the tab only when its own POST shows in `cdt list_network_requests`.
- `tests/deferred-deep-link.test.js` and `tests/record-only-ingest.test.js` ran the installed `omp` with `HOME` in a scratch directory. That `omp` outlived the daemon and logged into the directory, and the first test failed its cleanup with `ENOTEMPTY` in one gate run. Both tests now put a stub `omp` first on `PATH`.
- The gate passed on `f6ed101`, whose tree equals `origin/master` at `7ed13a2`. It ran 388 Rust unit tests, 9 Rust integration tests, 180 Node tests, both `node --check` commands, `tests/smoke.sh`, release Clippy with `-D warnings` and 105 ERT tests with checkdoc.
- `~/.local/bin/triage` matches that tree's release build byte for byte, with SHA-256 `bed15f9f6e807a04dfefe134f0d95de37d9addc88fa1398a7cb9a9d141ab87fb`. `triage.service` restarted at 14:37:11 PST with its `ExecStart` unchanged and serves `/v1/queue`. Another session installed a binary at 14:25:20 that the daemon had not yet started. That binary is kept in `/tmp/omp-card-close-rollback.UBcEXj/`.

## A brief reopens an ompsdk session that omp stopped saving (2026-12-16)

- Nick kept getting the card `Stopped: omp stopped saving its transcript` each time he dispatched a brief to it. PR #15 parks such a session and leaves its copy open in the pool, because that copy holds work the transcript lacks. A brief to the card prompted the same copy. Triage reads replies from the transcript, which the copy no longer wrote. `stalled` in `src/cards/ompsdk_track.rs` then wrote the same stop again. `triage.service` logged three dispatches to `01a27a59-1624-719f-83a2-5ba3981f0dbd`, and a new stop followed each one 34 to 42 seconds later. The copy's turns also ended in provider HTTP 400 errors, `invalid encrypted reasoning`, `data retention mode 'default' is not available for this model` and `Remote compaction response missing choices[0].message.content`.
- The card's source line names the pane-close bug. That bug is separate and shipped in PR #19.
- `unsaved(entry)` is true when `revived_len` is above zero and the transcript still has that length. `reopened(client, entry)` runs in `launch_brief` after the bind and the steer attempt, and in `request_report`. For a loaded entry that is unsaved it sends `session/close`, then `session/resume`, and returns `UNSAVED_PROMPT`, which opens the next prompt. The daemon forgets the session on its old child, and the resume loads it from the transcript on the pool's current worker. A turn that still runs and takes steering keeps the normal path. `open_cli` already closed the session before `omp --resume` and did not change. Nothing resets `revived_len`. The check turns false once the reopened copy writes to the transcript.
- The stop from PR #15 stays. Recovery runs only on a brief or a final-report request, because it can drop work, and the card says so before Nick dispatches.
- The close can save the work. In the live check omp wrote the entries it had held once the transcript path took writes again. The transcript had 20 entries at the freeze and 122 after the brief. Entries 21 to 84 carry timestamps from the frozen minutes. They include the tool result, the session's reports and the revive prompt. The card now says a brief drops `any work omp still cannot save`, and `UNSAVED_PROMPT` says the work `may be gone`.
- `ompsdk_brief_to_a_session_that_stopped_saving_reopens_it_from_its_transcript` and `ompsdk_report_request_to_a_session_that_stopped_saving_reopens_it_from_its_transcript` in `src/cards/tests.rs` cover both entry points. Both fail with `ompsdk_track.rs` from `7ed13a2`. The report test then sees `["session/resume","session/prompt","session/prompt"]` where it requires `["session/close","session/resume","session/prompt"]`.
- The live check ran the deployed build on a scratch triage at port 7391 with its own ompsdk daemon and omp 19.7.0. A freeze takes a read-only copy of the transcript inside a read-only directory, swapped in during a turn. A plain `cp` and `mv` swap does not freeze the session, because `#reopenIfReplaced` in oh-my-pi's `session-storage.ts` reopens the path. A read-only copy in a writable directory does not either. The transcript kept growing there and its mode returned to 644. With both read-only, omp logged `Session persistence error` with `EACCES`, triage wrote `done:ompsdk:01a27fc3-82c4-7243-8e26-59702984d5b9:stopped1797440100128`, the entry read `loaded=true`, `cut=true`, `parked=true` and `revived_len=116471`, and the pool listed the session with `prompting: 0`. After I restored the modes, a brief to that card added a `session_exit` entry and a `session_activation` entry to the transcript, the prompt opened with `UNSAVED_PROMPT`, and the session reported on card `692ab2d2`.
- An edit to `ompsdk-sessions.json` cannot stand in for a freeze. I set `revived_len` to the transcript length for a session the pool no longer held, and the brief's prompt carried no notice. The prompt was entry 23 of a transcript that had 19 entries at the edit. That fits a resume that wrote three entries and changed the length before the check ran.
- omp caused the freeze. oh-my-pi PRs #23052 and #23054 fix it, the local `omp/19.7.0` build carries both, and the `omp-patch-hold` cron job holds that version until upstream merges them.
- `cards::tests::manual_resume_through_a_question_closes_report_cards` failed once in a gate run at a load average near 60. Its first tick wrote no card, and a failed tmux call gives that result. It then passed 616 runs alone, most of them in parallel, 20 full runs of the test binary and 25 runs of `cards::tests` on 192 threads. The kernel on this host refuses to run a script that a process holds open for writing. A write handle on the fake tmux script, inherited across a spawn, could fail the call that way. No traced run showed it. `strace -f -Z -e trace=execve` reported no `ETXTBSY` in three full runs, in three runs of `cards::tests` pinned to two cores or in eight runs pinned to one core. The `pids.events` counters of the session's cgroups show that no fork was refused. The cause is unknown. Tracing slows the binary enough to fail server tests on their time limits, and those failures say nothing about an untraced run.
- `server::tests::plan_dispatch_reports_mode_toggle_failure_as_422` failed one full run in twenty at a load average near 75, on the 5-second limit in `http_request_with_headers`. The test takes 2.1 s alone, because a plan dispatch waits for the pane by design. `HTTP_GUARD` in `src/server/tests.rs` now gives `http_request_with_headers` and `send_raw` 30 seconds.
- The gate passed on `df433cc`, whose tree equals `origin/master` at `6129143`, the merge of PR #21. PR #20 merged first as `4553dcf`. The gate ran 392 Rust unit tests, 9 Rust integration tests, 180 Node tests, both `node --check` commands, `tests/smoke.sh`, release Clippy with `-D warnings` and 105 ERT tests with checkdoc.
- `~/.local/bin/triage` is that tree's release build, with SHA-256 `ed554c4dcfcb3093228b7438de27a8cb1c7a82ca0e3f583dd434dd5b7cbfecaa`. `triage.service` restarted at 08:44:49 PST, and the pool listed the same sessions before and after. `/tmp/triage-stopped-loop-rollback/` keeps the PR #19 build as `triage` and the PR #20 build as `triage-pr20`.
- `01a27a59-1624-719f-83a2-5ba3981f0dbd` stays parked with `revived_len=2778493`, which is its transcript's length. A brief to its card or a final-report request now closes it and reopens it from the transcript.

## Plan into carries out its plan before it reports (2026-12-16)

Session `01a27ff1-29ae-701e-a245-5f1af9cb8d50` treated the approved plan as its result. The brief said another model would do the work. The ompsdk host approved the plan but gave the executor no instruction to start. Session `01a28044-61f6-777a-9ce9-cbec6abab39f` finished its dashboard but put an optional identity check under `Remaining:`. Triage treated that line as unfinished work and showed a blocking card.

`answer_or_card`, `deliver` and `answer_plan` now call `approve_and_hand_off`. After approval, `hand_off` steers the running turn or prompts the same session if the turn has ended. `settle` calls `recheck_due` before publishing a Plan into execution report that leaves work open. The session gets one chance to finish the work it owns or explain what blocks it. `launch_brief` resets the saved `rechecked` flag for the next brief. `trail` reads the task after the plan mode to keep an investigation's recommendation on its card. `PLAN_INTO_INSTRUCTION`, `PLAN_REPORT_STEP` and `REPORT_STEP` distinguish approved work from optional checks and checks that must wait. The README documents the handoff and recheck.

On the scratch service, `01a280e4-68b5-7488-b4b6-a96cbbf426c3` received the handoff as a steer, wrote `a.txt` and produced one Complete card. Session `01a280e6-fb4d-7455-ba4d-e7d6ea24d9bc` wrote `b.txt` on its first turn. The repeat, `01a280ea-5e7d-73da-96c6-cc44d7494845`, stopped before writing `c.txt`. Triage held that report back. After one recheck the session wrote the file and produced one Complete card. On the live service at `127.0.0.1:7340`, `01a280ed-93b8-71b8-aa85-985f872713e5` received the handoff after the proposal returned and before the executor read the plan. It wrote `ok` to `live.txt`. I acknowledged its only card, `done:ompsdk:01a280ed-93b8-71b8-aa85-985f872713e5:f19f850b`, which read Complete.

All eight regression tests failed with both production files restored from `6129143` and passed with the fix. `/tmp/plan-into-finish/` holds `against-master.log` for the six ompsdk tests and `master-trail.log` and `master-brief.log` for the other two. The final gate on `f6b19a0` passed 404 Rust unit tests, 9 Rust integration tests, 180 Node tests, and 105 Emacs tests. Both JavaScript syntax checks, the build, smoke, release Clippy with `-D warnings` and checkdoc passed. The gate log ends in `GATE-OK`.

PR #22 merged to `master` as `588d0d0`. `triage.service` runs the release binary from `4b6002c` at `~/.local/bin/triage` with the same `ExecStart` flags. Commit `f6b19a0` adds only tests. A source rollback uses `git revert -m 1 588d0d0` on a new branch through a PR. The binary rollback is `install -m 755 /tmp/plan-into-finish-rollback/triage ~/.local/bin/triage && systemctl --user restart triage.service`.

## Plan into hands the brief to its executor and rechecks an incomplete report (2026-12-16)

A four-week audit of the ompsdk sessions covered 679 accessible transcripts. It found 713 Plan into runs, 712 with approval evidence. Approval was not the common failure. The common executor-side gaps were a plan that narrowed the brief, an `Incomplete` report that left a requested item under `Remaining:`, and a report that claimed a gate the brief had already approved.

omp restores an approved plan after compaction (`#buildPlanReferenceMessage` in `acp-agent.ts`). Nothing restores the launch brief. `PLAN_HANDOFF` named the plan and not the brief. `recheck_due` also fired only on `StepOpen`. An `Incomplete` card with an open item went straight to the inbox.

`brief_prompt` appends the brief's path and tells the executor to do every brief item, including one the plan left out. `answer_or_card` and `settle`'s recheck use it. Reviewed plan approvals keep the plain `PLAN_HANDOFF`. `recheck_due` also accepts an `Incomplete` card whose action or `Remaining:` items are nonempty. Provider errors never reach that path, and investigations keep their exemption. `hand_off` takes the message text.

`ompsdk_plan_into_handoff_names_the_brief_that_authorized_the_plan` and `ompsdk_incomplete_report_that_leaves_work_open_goes_back_once_before_its_card` in `src/cards/tests.rs` cover both. Both failed with `ompsdk_track.rs` restored from `5b4b33f` and pass with the fix. `fake_scenario` in the tests treats a handoff or recheck prompt as the plain scenario. That text now carries the brief path and no `SCENARIO` word.

The full gate passed on the final tree. It ran `cargo test --release`, the release and debug builds, both `node --check` commands, the Node suite (105 tests), `tests/smoke.sh`, release Clippy with `-D warnings`, and the Emacs suite with checkdoc (105 tests).

PR #23 merged to `master` as `bf92039` from `d31582a`. `~/.local/bin/triage` is the merged release build with SHA-256 `4481bc37dd89bcfa43aaf83439ba9db5a91f75df7d6152f01e03cc1bf3ef2f0a`. `triage.service` restarted and `/proc/3750617/exe` has that hash.

The live check posted a two-file task to `/v1/sessions` on `127.0.0.1:7340` in `/tmp/plan-into-live`. Session `01a281d0-3790-76d7-9d61-f31901eb7763` received the handoff as steering that carried `triage-brief-8ccc5d59-b255-4a65-8eaa-2343288cd7d8.md`. It wrote `first.txt` and `second.txt` with the right contents and ended `ENVOY_STATUS: complete`. Its only card was the final report. One turn finished the work, and triage never held a report back.

A source rollback is `git revert -m 1 bf92039` on a new branch through a PR. The binary rollback is `install -m 755 /tmp/triage-deploy-backup/triage ~/.local/bin/triage && systemctl --user restart triage.service`.

## Hand-started sessions report without a request (2026-12-17)

The cause is PR 17 (`03cdfcf`, merged `90db1d4`). It removed `chase_missing_reports`, the only path that typed the one-line report request into a pane a person started by hand. Live `card.info` rows with `source.uri` like `tmux:%` show `no-final-report` 18 on 2026-12-15 and none after it, while `reply` rose from 7 to 26 a day before and 46 on 2026-12-16. Those hand-started reply cards never got the STAR format.

The fix is in `write_report_format` in `src/cards.rs`, which writes `report-format.md` beside the database. `serve` calls it at startup, and `report_request` uses the same function. An in-memory database writes nothing. Without that check the `server::` tests wrote `report-format.md` into the repository root. The omp extension `~/.omp/agent/extensions/triage-report.ts` appends that file to the system prompt only of an interactive main session inside tmux whose first message is not a triage brief. A brief shows by its path under `triage/briefs/` or by the `ENVOY_STATUS` text, the same check as `hands_over_brief` in `src/omp.rs`. Goal, Plan and Plan into dispatches are all left out. A restored session is classed by its first message. Headless runs, autorules, subagents and triage briefs skip it. A short instruction in `APPEND_SYSTEM.md` left the reply shape unchanged, and an `@` import there loaded the file into every main session. The README and the skill describe the same behavior.

The red run of `tests/xdg-state-daemons.test.js` `interactive replies stay in the inbox without typing into either pane` failed with `ENOENT … report-format.md` against the installed binary (`/tmp/manual-session-reports/red.log`). It passed with the fix (`green.log`).

The gate passed on the final tree. It ran `cargo test --release` (415 unit, 2 + 4 + 1 integration), 180 Node tests, `tests/smoke.sh`, `cargo clippy --release -- -D warnings`, and `make -C emacs check` with 105 ERT tests. The log ends in `GATE-OK` (`/tmp/manual-session-reports/gate2.log`).

PR 25 merged as `815f215` from commit `1e515fd`. The daemon binary is `target/release/triage` from that tree, with SHA-256 `626701ce172f397e10d2d1e6484626bbcf7d7fb108bcda3b0a49656dc0ac0140`. `triage.service` restarted at 07:09:21, and its `ExecStart` did not change.

The source rollback is `git revert -m 1 815f215` on a new branch through a PR. The binary rollback is `install -m 755 /tmp/manual-session-reports-rollback/triage ~/.local/bin/triage && systemctl --user restart triage.service`. Deleting `triage-report.ts` from the live extensions and the chezmoi source reverses the omp side.

The chezmoi commit `e73f5c11` on `origin/main` (`ilocn/dotfiles`) adds `triage-report.ts` and its test and drops the earlier paragraph from `encrypted_APPEND_SYSTEM.md.age`. Later commits on `origin/main` add the Goal and restored-session cases, the `every-session-prompt-cost` TTSR rule and the skill text. The chezmoi source also holds Nick's paragraph that begins "you should eagerly use workflowz and subagents", taken from the live `APPEND_SYSTEM.md`. Local `main` in the chezmoi source equals `origin/main`. PR 26 (`7f065d3`) corrects the README paragraph that named `APPEND_SYSTEM.md`.

Live checks on 2026-12-17 ran against a fresh omp pane in `/tmp/triage-spike`. A session started with the extension ended `complete` with a `Done:` title and the STAR lines. The question "What is 2+2?" in the same pane stayed `reply` with title `4`. `omp -p` answered "No" when asked whether its system prompt held the "Triage report format" heading. `bun test extension-tests/triage-report.test.ts` passes. The spike cards were acknowledged, the session killed, and `/tmp/triage-spike` removed.

## Reply cards get a plain headline and no STAR labels (2026-12-17)

An info card's title was the first 80 characters of its reply, Markdown included. A link title showed its raw `[label](url)` and stopped mid-word. Both clients also drew an info reply under a `Result` rule, and an empty `Action` rule followed it. The cause sat in `headline_of` and `queue_ended_card` in `src/cards.rs`, and in `ui/app.js` and `emacs/triage-render.el`, which labeled the reply as a STAR result.

The fix stores a plain title. `headline()` in `src/cards.rs` turns the chosen line into plain text using `plain_inline()`. That keeps link labels and drops paired bold marks outside code. `fit_headline()` keeps a line of 120 characters or fewer whole. A longer line ends at its last sentence or word.

The web draws an info reply under a visually hidden Reply heading. A note with no recommended action gets a hidden Note heading. The Action label appears only when the card has a recommended action. Emacs hides Markdown marks and opens links from their labels using `mouse-2` or `C-c RET`. A lone `*` or `_` stays visible. The README describes the new behavior.

The change is display only. The STAR report format in `report-format.md` stays as it was. Stored cards keep their titles. The reply keeps its full body under the title, and Copy still takes the whole answer.

Fix pull request #27 merged as `2f2ef9d`, from commit `c47176d`. The gate ran on the fix tree. `cargo test --release` passed 415 unit tests and the integration suites. The Node suite passed 180 tests. `tests/smoke.sh`, `cargo clippy --release -- -D warnings` and `make -C emacs check` passed, the last with 105 ERT tests. The log ends in `GATE-OK` at `/tmp/triage-ac102462-run/gate-fix.log`.

Tests pull request #28 merged as `60fb3b2`, from commit `c1d1c9d`. Its final gate passed on the test branch with 417 unit tests, 180 Node tests, smoke, clippy, and 107 ERT tests. The log is `/tmp/triage-ac102462-run/gate-final.log`.

The old-code proof ran in `/tmp/triage-ac102462-proof`. It holds the product files of `7f065d3` and a test-only shim for the two new names. Three Rust tests fail, `a_headline_shows_a_link_label_and_ends_at_a_sentence`, `a_long_headline_ends_at_its_last_sentence_or_word` and `invalid_status_word_still_queues_a_card`. One Node test fails, `an info card shows its final reply once, under no STAR label, and never as a Plan`. Two ERT tests fail, `triage-render-test-info-reply-has-no-star-labels` and `triage-render-test-markdown-markup-hidden`. The proof tree also fails `triage-daemon-test-client-matches-its-daemon-build`, because it pairs the new daemon with the old client. That failure is an artifact of the proof setup. The logs are `proof-rust.log`, `proof-node.log` and `proof-emacs.log` in the run directory.

The daemon runs `~/.local/bin/triage` with SHA-256 `ec775affb605f27a35a570eaf032eafac43d280733ba543fda07c70fd3291beb`. The unit restarted at 10:00 with its `ExecStart` unchanged. `/v1/queue` kept its one card. The served `sw.js` names `triage-shell-v42`.

The Emacs client hash is `ecb5c733fd211c4640c505ccc57a4d558cfaeaa16387a8f2d02cd886d149c6db` in the daemon, in the Fedora load directory and in the Mac's Syncthing copy. Fedora and the Mac both report a stale flag of `nil` after `triage-reload`.

The live check card `done:%792:130a176f` showed the plain title at 1440 and 390 pixels wide. It had Reply and Note sections, a horizontal overflow of 0, and each element ID appeared once. Fedora and Mac Emacs drew the same text, and the Markdown marks were hidden. The card showed one unlabeled rule above the reply. Its note sat under that rule with only the Note label. The card was closed with HTTP 200, and its tmux pane is gone.

The daemon rollback is `install -m 755 /tmp/triage-ac102462-rollback/triage ~/.local/bin/triage && systemctl --user restart triage.service`. The source rollback is `git revert -m 1 2f2ef9d` and `git revert -m 1 60fb3b2`, each on a new branch through a pull request. The Emacs rollback restores `emacs/triage-render.el` from `7f065d3`, then runs `triage-reload` on each machine.

## Cards name the engine that ran them (2026-12-17)

Triage cards hid which engine ran their session. The daemon stores `engine` on ompsdk and jcode cards. A tmux pane card stores none, because omp is the harness in a pane. A producer's card ran nothing. The web inbox and the Emacs client drew only the facts From, Directory, Pane, Kind, priority and age, so the engine was invisible.

The fix stays in the two clients. Both show an Engine fact after Pane. The fact reads the stored engine. A card with a `source.pane` and no stored engine shows `omp`. A card with neither omits the Engine fact. The daemon, its card data and the history projection are unchanged. The service worker cache moves to `triage-shell-v43`. The README gained a paragraph after its facts paragraph that describes the fact.

Fix pull request #29 merged as `a6f518e`, from commit `a71cdeca66`. The gate ran on the fix branch and passed with 426 Rust tests, 180 Node tests, smoke, clippy and 107 ERT tests. Its log is `/tmp/triage-e28555a3/gate-fix.log`.

Tests pull request #30 merged as `c41680d`, from commit `dfa11f018d`. It adds `a card names the engine that ran its session, and a producer card names none` to `tests/card-content.test.js` and `triage-render-test-facts-name-the-engine` to `emacs/test/triage-render-test.el`. Both fail on the unfixed tree at `60fb3b2`. The Node run exits 1 with `not ok 3`. The ERT run exits 2 with one unexpected result. The logs are `/tmp/triage-e28555a3/node-red-proof.log` and `/tmp/triage-e28555a3/emacs-red-proof.log`. The final gate on `c41680d` passed with 181 Node tests and 108 ERT tests. Its log is `/tmp/triage-e28555a3/gate-final.log`.

The daemon runs `~/.local/bin/triage` with SHA-256 `3a81af09ec6932a3`, built from `a6f518e`. The previous binary, SHA-256 `ec775affb605f27a`, is at `/tmp/triage-e28555a3/rollback/triage`. The unit restarted with its ExecStart unchanged. The served `sw.js` names `triage-shell-v43`. The client hash in the daemon and on both Emacs instances is `bcb3155b2f68146ced0514ca49b69b3511ef8430472e39c6c85ee93ec40f8d3c`, and both stale flags are `nil`. Both machines load `triage-render.el` with SHA-256 starting `85bc03d37446`.

Live check. The ompsdk card showed `Engine ompsdk`. The pane card showed `Engine omp`. Both were checked at 1440 and 390 pixels wide. Each page had an overflow of 0. The producer card showed no Engine fact. The three cards were closed, and the check pane is gone.

The Emacs client drew the same facts on Fedora and on the Mac. Stepping the deck from a non-interactive call stays on the top card. I called the live client's `triage-render--facts` on each live card instead. The ompsdk card showed `Engine ompsdk`, the pane card showed `Engine omp`, and the producer card's facts row held no Engine. Each deck's top card also drew its Engine fact.

The daemon rollback is `install -m 755 /tmp/triage-e28555a3/rollback/triage ~/.local/bin/triage && systemctl --user restart triage.service`. The source rollback is `git revert -m 1 a6f518e1116e94fb353acf75a11972083c8c06bc` and `git revert -m 1 c41680d1bd0605e27d4f0350f647f57423974124`, each on a new branch through a pull request. The Emacs rollback restores `emacs/triage-render.el` from `60fb3b2`, copies it to both machines, then runs `triage-reload` on each.

## Triage ships the ompsdk audit endpoint (2026-12-17)

The autorules rule `autorules-ompsdk-audit` fired at 2026-12-17 11:17Z and failed with `triage: /home/magicuser/.local/share/triage/triage.db.audit.sock: No such file or directory (os error 2)`. The subcommand and its socket server lived only on `feat/nightly-ompsdk-cut-audit`, which was not in master. The 11:55 PST install of master `cc8ef6c` carried no audit code. `triage ompsdk-audit --help` printed `unrecognized subcommand`.

The branch rebased onto `cc8ef6c` in the worktree `.worktrees/nightly-cut-audit`. The one conflict was in `src/server.rs` inside `serve`. Master's `write_report_format` call stays first, then the branch's `audit::start`. Both error paths are kept. The rebased commits are `2cebc75`, `b040db7` and the README commit `9695d37`.

Gate on `9695d37` passed. `cargo test --release`, both `node --check` files, `node --test tests/*.test.js` (181 pass), `cargo build && tests/smoke.sh`, `cargo clippy --release` and `make -C emacs check` all exit 0. The logs are in `/tmp/triage-audit-gate2`. PR #33 merged as `9d6f152`, and its tree matches the tested `9695d37` tree.

The live daemon runs the dsh engine branch, `feature/dsh-acp-engine`, which forked before PR #33. A build of that branch alone has no `ompsdk-audit` subcommand. The 17:58 PST install of such a build removed the endpoint that the 17:31 PST install of `9d6f152` had added. The branch `integrate/dsh-with-audit` merges `origin/master` into the dsh branch at `90a905c`. Its one conflict was in `src/cards.rs`, where each side added lines after the module list. The merge keeps `mod dsh_track;`, the `dsh_track` re-exports and `pub(crate) use ompsdk_track::run_audit;`. PR #38 offers the branch to `feature/dsh-acp-engine` and is open.

`~/.local/bin/triage` holds a release build of that branch, and its SHA-256 starts `382ad80fac5d`. The build ran at merge commit `1f56daa`. The branch tip `2fa55d7` adds master's PR #37, which changes only tests and the README. A release build of `2fa55d7` is byte-identical to the installed binary. The gate on `2fa55d7` passed with every step at exit 0 and 489 unit tests. The logs are in `/tmp/triage-audit-gate5`. `triage.service` restarted on the build at 21:45 PST with its `ExecStart` unchanged, which keeps the `--dsh-bin` and `--dsh-route-dir` flags. The daemon listens on `~/.local/share/triage/triage.db.audit.sock`, a socket with mode 600 owned by magicuser. The queue on port 7340 answers 200.

`~/.local/bin/autorules-ompsdk-audit --dry-run` exits 1 on the live pair with `triage: hub does not support the audit protocol`. The request reaches Triage. Triage refuses it because the running ompsdk hub, PID 1609545, started on 2026-11-25 and reports `binary_replaced: true` and `audit_protocol: null`. The installed ompsdk binary, built from `feat/nightly-ompsdk-cut-audit` at `118976b`, reports protocol 1. The hub restarts on it by itself once no pool holds a session (`restart_due` in `~/Documents/projects/ompsdk/src/daemon.rs`). A restart of `ompsdkd.service` by hand cuts every running turn in the `triage` pool. That ompsdk branch is one commit ahead of ompsdk `main` and is not merged there. A build of ompsdk `main` would drop protocol 1.

The installed pair works together on scratch sockets. A second `ompsdk serve` on a private socket reported `audit_protocol: 1`. The installed `triage serve`, given a scratch database and that socket, bound its audit socket with mode 600. `triage ompsdk-audit --dry-run` against it printed `{"cards_written": 0, "dry_run": true}` and exited 0. The scratch run sets `HOME`, `XDG_DATA_HOME` and `XDG_RUNTIME_DIR` to a private directory, which keeps it off the live database and the live draft socket.

The rule fires daily at 03:17 America/Los_Angeles. Its first fire, `035GDsRZySnioYihFGDMXO`, is `failed`. A fire succeeds only after the hub has restarted onto protocol 1. Read the history with `"$HOME/Library/Application Support/autorules/dagu/bin/dagu" history autorules-ompsdk-audit --dagu-home "$HOME/Library/Application Support/autorules/dagu" --config "$HOME/Library/Application Support/autorules/dagu/config.yaml"`.

Rollback to the dsh build that lacks the endpoint is `install -m 755 /tmp/triage-audit-rollback/triage.dsh-90a905c ~/.local/bin/triage` followed by `systemctl --user restart triage.service`. The source rollback of the endpoint is a revert PR of `9d6f152`.

## The brief's Remaining rule no longer trips the approval rule (2026-12-17)

Every brief carries the report format from `REPORT_STEP` in `src/cards.rs`. One bullet in it, added by `5b4b33f` on 2026-12-16, matched the first pattern of `~/.omp/agent/rules/brief-is-the-approval.md`. That rule checks replies and `write`, `edit` and `task` calls, so omp cut off a plan or report write that copied the bullet. The transcript audit of 2026-12-17 counted 22 such cuts in 21 sessions.

The bullet now reads "Name the real blocker on every `Remaining:` line for an item the brief asked for, and never name Nick's approval as that blocker. An item the plan left out names the plan's reason." It states the same rule. None of the five patterns of the approval rule matches it. The README needed no edit, and briefs written before the install keep the old bullet.

Fix pull request #34 merged as `c304fcd`, from commit `ed9e6bda7e`. The gate passed on the fix branch with `GATE_EXIT=0`: 417 Rust unit tests, plus the other Rust targets, 181 Node tests, clippy, smoke and 108 ERT tests. Its log is `/tmp/triage-5f589032/gate-fix.log`.

The live daemon runs a release build of `c304fcd`, with the binary's SHA-256 starting `fc3373de`. `strings` finds the new bullet once and the old one zero times in `~/.local/bin/triage`, and `~/.local/share/triage/report-format.md` shows the same. No brief had been written since the install when this entry was written, so the fresh-brief check waits on the next dispatch.

Test pull request #35 merged as `b9bacf6`, from commit `079a35f96c`. It adds `a_brief_never_words_a_step_as_waiting_on_approval` to `src/cards/tests.rs`. The test builds a brief for every start and task and fails when it holds a phrase that the first pattern of the approval rule matches. With the fix reverted, the test fails on its assertion (`/tmp/triage-5f589032/rust-red-proof.log`, exit 101, one panic at the assertion, and the build succeeds). With the fix restored, it passes. The final gate on `079a35f96c` passed. It exited with `GATE_EXIT=0` and ran 447 Rust tests, 181 Node tests and 108 ERT tests. The log of that run is at `/tmp/triage-5f589032/gate-final.log`.

Rollback is `install -m 755 /tmp/triage-5f589032/rollback/triage ~/.local/bin/triage && systemctl --user restart triage.service` for the daemon, and `git revert -m 1 c304fcd` and `git revert -m 1 b9bacf6` on new branches through pull requests for the source.

## Open in CLI opens a session whose lease omp cannot probe (2026-12-17)

`omp session lease --json -- <id>` on this host answers `{"held":[],"unknown":["<id>"]}` for every session id, including one that never existed. PR #33 made `held_by` return `lease inventory incomplete` for any id under `unknown`. Open in CLI and the dispatch of a reloaded card both called it. Triage refused both for every ompsdk session on this host. On the dsh branch, the unit test `ompsdk_next_prompt_sends_the_text_once_as_a_prompt` failed the same way, because it reaches the real omp.

The probable cause is the omp worker daemon. omp 19.7.0 sends the ids it does not hold in process to the daemon at `~/.omp/run/daemon/daemon.sock` as a `probe` request. Any failure of that request marks the ids `unknown`. The running daemon, PID 1596774, started on 2026-12-04 from a 19.4.8 binary that holds no lease-broker code. The probe reply itself was never captured, which leaves this cause inferred. The daemon was left running, because it supervises other sessions' processes.

PR #36 merged as `2380b71`. `lease_held` in `src/cards/ompsdk_track.rs` returns `Result<Option<bool>, String>`, where `None` means omp could not probe. `held_elsewhere` serves a person's own action on a card. It logs `triage: ompsdk: omp could not probe the lease of <sid>` and lets the action go ahead, because omp takes the session lease itself when it resumes the session. `protected()` in `src/cards/ompsdk_track/bookkeeping.rs` maps `None` to `lease inventory incomplete`. The sweep deletes tracker entries and still stops on an unprobed lease. A lease that omp reports as held still refuses Open in CLI with `session is held by another omp`.

PR #37 merged as `e59785d`. It adds `ompsdk_open_cli_opens_a_session_whose_lease_omp_cannot_probe` and `ompsdk_reloaded_card_dispatch_retracks_a_session_whose_lease_omp_cannot_probe` to `src/cards/tests.rs`. The fake omp in `ompsdk_cli_bin` reports `unknown` when `$HOME/lease-unknown` exists. With `held_elsewhere` returning an error for `None`, both tests fail with `lease inventory incomplete` (`/tmp/triage-lease-fix/red.log`, exit 101). With the fix restored, both pass. The gate on `eff37d8` passed with every step at exit 0 and 451 unit tests. The logs are in `/tmp/triage-lease-gate`. The same PR adds two README sentences. One states the unprobed-lease rule. The other says to install a build of `master` or of a branch that contains `origin/master`.

The source rollback is `git revert -m 1 2380b71` on a new branch through a pull request.

## Daemon, master and both Emacs clients match again (2026-12-18)

Fedora Emacs showed "Client differs from the daemon". The daemon ran `2fa55d7`, a release build of `integrate/dsh-with-audit`, whose client hash is `b39ea5b689b89f48…`. The Fedora checkout sat on the old local `master` (`4a33c61`) with 18 uncommitted edits, and its client hashed to `d507c33a211ffd64…`. The Mac's copy carried the same stale files. The cause is a daemon built from a branch that master did not yet contain, while Emacs loads the checkout's `emacs/` directory directly.

PR #38 merged the integrate branch into `feature/dsh-acp-engine` as `f1bb3db`, with a tree identical to `2fa55d7`. PR #39 merged that branch into master as `ddd9888`. Master's tree equals the daemon's build. The daemon needed no rebuild or restart.

The gate ran on `f1bb3db` in a clean worktree and passed. It ran 489 Rust unit tests, 181 Node tests with `TRIAGE_BIN` set to the release binary, smoke, clippy and 108 ERT tests. A first Node run without `TRIAGE_BIN` failed three tests that need the built binary. The variable was missing and the code was fine.

Every uncommitted edit is recoverable. Before the checkout moved, the 18 dirty files went to `/tmp/triage-sync-backup/dirty-files.tgz`, to `dirty.patch` beside it and to the ref `refs/backup/triage-dirty-20261218`. Every changed Emacs file was found in committed history or already exists upstream. The README edit was an older wording of text master now holds. The checkout then moved to `ddd9888` with the conflicting working edits dropped and two stray untracked test copies removed. Both are in the backup.

Both Emacs daemons ran `triage-reload`. Fedora and the Mac now report `triage-api-client-sha` equal to the daemon's `emacs` value, a nil stale flag and a connected queue. The Mac got its files by `scp -p` because Syncthing had not carried them. One empty `triage-draft` object of the old record shape survived the reload on the Mac and made every queue update fail in `plz--respond`. Removing that empty object let the queue connect.

The source rollback is `git revert -m 1 ddd9888` through a pull request. A lost edit comes back from `refs/backup/triage-dirty-20261218` or the tarball.

## Emacs keeps a tall card's actions on screen (2026-12-18)

A long card pushed its Action section and key dock below the window. Answering it meant scrolling to the end. Of 400 cards measured from the history, 150 are taller than a 243x56 terminal frame.

The deck now pins that part. `triage-inbox--pin-sync` splits a window off the bottom of each deck window whose card is taller than the window. The pinned window shows the same `*triage*` buffer from the Action section on. An overlay with a `window` property hides that part in the deck window, and the card shows it once. One buffer keeps every key, button and section working with no second copy of the deck's state. The pinned part takes at most two thirds of the height. A taller Action section is pinned from its first choice, which `triage-render--action` marks with the `triage-choices` text property. When the choices are taller than that too, the card scrolls whole, as three of the four sample cards do in an 80x24 terminal.

The window work runs from a zero-delay timer, because `window-configuration-change-hook` runs while redisplay is inhibited. `pre-command-hook` selects the deck window for a key pressed in the pinned one. A button picked with the mouse leaves the pinned window selected. Marked text keeps it selected too, which lets a key copy a region dragged there. `triage-inbox-wheel` takes over `mwheel-scroll` and names the deck window in the event. The wheel over the pinned window then scrolls the card. `quit-window-hook` closes the pinned window with the deck. The overlay stays in the hidden buffer after `q`, and the first update after the deck shows again replaces it. The pinned window carries `no-other-window` and `no-delete-other-windows`, and each change the deck makes sets `tab-bar-history-omit`.

These designs lost. The Action section above the body puts the answers before the evidence. Folded sections hide content. A header line or mode line is too small for the choices. A side window spans the frame. A second buffer or an indirect buffer makes a second copy of the deck's state. An `invisible` overlay moves point in the pinned window, and a pinned button picked with the mouse then puts point at the start of the hidden part.

`tests/emacs-initial-inbox-loading.test.js` evaluates `triage-inbox--render` without the rest of the file. It gained a stub for `triage-inbox--pin-sync`, which the render now calls.

A deck buffer opened before `triage-reload` keeps the buffer-local hooks its mode gave it then, and the pinned window needs three new ones. After the reload the deploy added those hooks to the open deck in both Emacs daemons and drew the deck again.

PR #42 merged as `4b1ef10`. The gate ran on the tree of commit `31cb486`. It passed 495 Rust unit tests and the integration targets. It passed 184 Node tests, the smoke test and clippy. Emacs ERT passed 115 tests on Fedora Emacs 30.2 and on Mac Emacs 31.1. The daemon was rebuilt from that commit and restarted. It reports client hash `901443…df28`, and Fedora and the Mac both report that hash with a nil stale flag. A private daemon on port 7398 showed the pinned Action section and dock under a 70-line card. Pressing `M->` scrolled the deck window and left the pin's start unchanged.

The source rollback is `git revert -m 1 4b1ef10` through a pull request, then a rebuild, an install and the client deploy.

## A dsh turn is timed by its child's silence (2026-12-18)

A dsh planner turn that ran 30 minutes failed with `dsh session/prompt timed out`, while its child was still reporting. Run `dsh:triage-brief-591e612e-211b-488d-81dc-a2b76095cc1b` (session `0cce60ad-48c9-41f6-8274-67c8a6dba4b0`) did 85 tool calls over 1706 seconds, and its longest gap between records was 460 seconds. The cut came from `call_serving` in `src/dsh.rs`. It set one deadline when it wrote the request, and `prompt_deciding` passed `TURN_TIMEOUT` (1800 seconds). Every prompt turn ended 30 minutes after it started.

The fix restarts the wait after each batch of child events. `TURN_TIMEOUT` and `CALL_TIMEOUT` now bound the child's silence, and a turn has no length limit. A child that sends nothing still fails at the limit with the same text, `dsh {method} timed out`. The README states the rule in the dsh section.

The second defect was a stale record. Every error after the prompt was written returned before the run's record left `Sent`. The next daemon start then read it as a turn the restart cut and posted "Stopped when the daemon restarted during this turn." `end_failed_turn` in `src/cards/dsh_track.rs` closes a failed goal, planner or executor turn as `Ended` with stop reason `error`. It changes only a record still in `Sent`. A launch refused before the child starts does not reach it.

PR #40 merged as `c4d266a`. `triage.service` runs a release build of that tree, and the stale record of run `591e612e` was closed to `ended error` before the restart. The backups are in `/tmp/triage-0d09972b/rollback`. The restart posted no restart card. The rollback is `git revert -m 1 c4d266a` through a pull request, then the install and restart of the saved binary.

The regression tests are `a_child_that_keeps_reporting_outlasts_the_limit` and `a_silent_child_fails_the_call_at_the_limit` in `src/dsh.rs`, and `a_failed_turn_closes_its_record_and_a_restart_posts_no_second_card` in `src/cards/dsh_track.rs`. With the fix reverted, the first and third fail, with `dsh session/prompt timed out` and `Some(Sent)` respectively. The silence test passes both ways, because it guards the limit itself. The red log is `/tmp/triage-0d09972b/red.log`.

The soak ran the Plan into path on a scratch daemon with the worktree build and a fake child. Its planner reported every 300 seconds for 2100 seconds and returned a plan. The executor then ran and posted `executed` at level `info`. That card has no timeout text. The first two soak attempts failed on a fault in the fake child and not in triage. The soak needed a rerun.

The gate ran on `a61524b` plus the fixes in `3be5412379`. Rust tests, the Node tests, smoke, clippy and Emacs ERT all exit 0. Smoke ran on port 7395. Port 7393 was held by another worktree's daemon.

Master moved after PR #40 merged. PR #41 (`51c8fa1`) changed `launch` to take `Choices`, and its clippy problems broke the gate on the merged tree. The second pull request, PR #43, carries the regression tests and those gate fixes. It merged as `6f14fb8`. The daemon runs a release build of that tree.
