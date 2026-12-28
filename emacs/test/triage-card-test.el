;;; triage-card-test.el --- Pure ERT tests for the triage card model -*- lexical-binding: t; -*-

;;; Commentary:

;; Tests for `triage-card.el'.  Each fixture is a literal card alist shaped like
;; decoded daemon JSON.  JSON arrays decode to lists and false decodes to nil.
;; Fixtures use lists, and nil when the daemon sends false.

;;; Code:

(require 'ert)
(require 'triage-card)

(defun triage-card-test--status (card)
  "Return the label, tone and title of the status of CARD as a list."
  (let ((status (triage-card-status card)))
    (list (plist-get status :label)
          (plist-get status :tone)
          (plist-get status :title))))

(defun triage-card-test--ids (cards)
  "Return the ids of CARDS in order."
  (mapcar (lambda (card) (alist-get 'id card)) cards))

(defconst triage-card-test--catalog
  '((engine . "ompsdk")
    (thinking . ("low" "high"))
    (default . "n")
    (models . (((selector . "m") (name . "M") (efforts))
               ((selector . "n") (name . "N"))
               ((selector . "p") (name . "P") (efforts . ("max")))))))

(ert-deftest triage-card-test-status-prefix-reports ()
  "Report prefixes in info and plan titles set the status."
  (should (equal (triage-card-test--status
                  '((id . "i1") (kind . "info") (title . "Done: Ship it")))
                 '("Complete" positive "Ship it")))
  (should (equal (triage-card-test--status
                  '((id . "i2") (kind . "info") (title . "Agent done: X")
                    (body . "# Real title\nmore")))
                 '("Step left open" warning "Real title")))
  (should (equal (triage-card-test--status
                  '((id . "p1") (kind . "plan") (title . "Plan ready: P")))
                 '("Plan ready" nil "P"))))

(ert-deftest triage-card-test-status-legacy ()
  "Cards without a status fall back to their kind and refs."
  (should (equal (triage-card-test--status
                  '((id . "i3") (kind . "info") (title . "Plain") (refs . nil)))
                 '("Notice" nil "Plain")))
  (should (equal (triage-card-test--status
                  '((id . "i4") (kind . "info") (title . "Plain") (refs . ("x"))))
                 '("No final report" warning "Plain")))
  (should (equal (triage-card-test--status
                  '((id . "a1") (kind . "ask") (title . "Q")))
                 '("Waiting on you" nil "Q"))))

(ert-deftest triage-card-test-status-unknown-stated-value ()
  "An unknown stated status falls back to the legacy status."
  (should (equal (triage-card-test--status
                  '((id . "f1") (kind . "finding") (title . "F") (status . "bogus")))
                 '("Waiting on you" nil "F"))))

(ert-deftest triage-card-test-status-stated-value-wins ()
  "A known stated status beats the prefix and legacy status."
  (should (equal (triage-card-test--status
                  '((id . "i5") (kind . "info") (title . "Plain") (status . "complete")))
                 '("Complete" positive "Plain")))
  (should (equal (triage-card-test--status
                  '((id . "i6") (kind . "info") (title . "Plain") (refs . ("x"))
                    (status . "reply")))
                 '("Reply" nil "Plain")))
  (should (equal (triage-card-test--status
                  '((id . "f2") (kind . "finding") (title . "Done: X")
                    (status . "incomplete")))
                 '("Incomplete" negative "Done: X"))))

(ert-deftest triage-card-test-status-pending-verification ()
  "A complete report with checks left to a later event reads as pending verification."
  (should (equal (triage-card-test--status
                  '((id . "i7") (kind . "info") (title . "Done: Shipped") (status . "complete-pending-verification")))
                 '("Complete, pending verification" positive "Shipped"))))

(ert-deftest triage-card-test-heading ()
  "The heading is the first non-blank line when it is a Markdown heading."
  (should (equal (triage-card-heading "  \n\n  ## Title here  \nbody") "Title here"))
  (should (equal (triage-card-heading "plain first\n# Later") ""))
  (should (equal (triage-card-heading "####### seven") "")))

(ert-deftest triage-card-test-title-of ()
  "An info card shows its body heading, and other cards show their title."
  (should (equal (triage-card-title-of
                  '((id . "i") (kind . "info") (title . "T") (body . "# Head\nx")))
                 "Head"))
  (should (equal (triage-card-title-of
                  '((id . "i") (kind . "info") (title . "T") (body . "no heading")))
                 "T"))
  (should (equal (triage-card-title-of
                  '((id . "p") (kind . "plan") (title . "T") (body . "# Head")))
                 "T")))

(ert-deftest triage-card-test-info-with-step-and-pane ()
  "An info card with a step leads with plan and offers the pane actions."
  (let ((card '((id . "i1") (kind . "info") (title . "Plain")
                (star . ((action . "Do X")))
                (source . ((uri . "u") (label . "L") (pane . "%5")))
                (options . (((label . "Acknowledge") (recommended . t)))))))
    (should (eq (triage-card-lead card 0) 'plan))
    (should (triage-card-offers-p card 'do-next 0))
    (should (triage-card-offers-p card 'close 0))
    (should (triage-card-offers-p card 'peek 0))
    (should (triage-card-offers-p card 'jump 0))
    (should (equal (triage-card-label card 'jump 0) "Jump"))))

(ert-deftest triage-card-test-info-without-pane-leads-with-ack ()
  "An info card without a pane or step leads with ack and offers no close."
  (let ((card '((id . "i2") (kind . "info") (title . "Plain") (report_due . t)
                (options . (((label . "Acknowledge") (recommended . t)))))))
    (should (eq (triage-card-lead card 0) 'ack))
    (should (triage-card-offers-p card 'ack 0))
    (should-not (triage-card-offers-p card 'close 0))
    (should-not (triage-card-offers-p card 'request 0))))

(ert-deftest triage-card-test-files-offered-only-with-files ()
  "View file needs a card that hands over a file."
  (let ((card '((id . "f1") (kind . "finding") (title . "Batch"))))
    (should (triage-card-offers-p (cons '(files . ("/tmp/leads.csv")) card) 'files 0))
    (should-not (triage-card-offers-p card 'files 0))))

(ert-deftest triage-card-test-request-report-needs-due-and-pane ()
  "Request final report needs report_due and a pane on an info card."
  (should (triage-card-offers-p
           '((id . "i3") (kind . "info") (title . "Plain") (report_due . t)
             (source . ((uri . "u") (label . "L") (pane . "%5"))))
           'request 0))
  (should-not (triage-card-offers-p
               '((id . "i4") (kind . "info") (title . "Plain")
                 (source . ((uri . "u") (label . "L") (pane . "%5"))))
               'request 0)))

(ert-deftest triage-card-test-session-id ()
  "Ompsdk and dsh cards offer the same session actions, but no Jump.
Only a dsh card offers Context by its session address."
  (dolist (engine '("ompsdk" "dsh"))
    (let ((card `((id . "a1") (kind . "info") (title . "Plain") (engine . ,engine)
                  (source . ((uri . ,(concat engine "://session/abc")))))))
      (should (equal (triage-card-pane card) (concat engine ":abc")))
      (dolist (action '(cli close peek))
        (should (triage-card-offers-p card action 0)))
      (should (triage-card-offers-p (cons '(report_due . t) card) 'request 0))
      (should-not (triage-card-offers-p card 'jump 0))
      (should (eq (and (triage-card-offers-p card 'context 0) t) (equal engine "dsh")))))
  (should-not (triage-card-ompsdk-id
               '((id . "a2") (kind . "info") (engine . "omp")
                 (source . ((uri . "ompsdk://session/abc")))))))

(ert-deftest triage-card-test-restorable ()
  "Only exited info cards are restorable."
  (should (triage-card-restorable-p '((id . "exited:%3:x") (kind . "info"))))
  (should (triage-card-restorable-p '((id . "reload:exited:%3:x") (kind . "info"))))
  (should-not (triage-card-restorable-p '((id . "exited:%3:x") (kind . "ask")))))

(ert-deftest triage-card-test-has-step ()
  "A step needs an info card with a non-empty action."
  (should (triage-card-has-step-p '((kind . "info") (star . ((action . "Do X"))))))
  (should-not (triage-card-has-step-p '((kind . "info") (star . ((action . ""))))))
  (should-not (triage-card-has-step-p '((kind . "ask") (star . ((action . "Do X")))))))

(ert-deftest triage-card-test-finding-other-answer ()
  "A finding allows Other only through its question and only at that step."
  (let ((bare '((id . "f1") (kind . "finding") (title . "F") (allow_other . t)
                (options . (((label . "A")))))))
    (should-not (triage-card-other-allowed-p bare 0)))
  (let ((card '((id . "f2") (kind . "finding") (title . "F") (allow_other . t)
                (questions . (((label . "Q1") (question . "?") (allow_other . t)))))))
    (should (triage-card-other-allowed-p card 0))
    (should-not (triage-card-other-allowed-p card 1))))

(ert-deftest triage-card-test-other-question-opt-out ()
  "A question with allow_other nil refuses Other."
  (should-not (triage-card-other-allowed-p
               '((id . "a2") (kind . "ask") (allow_other . t)
                 (questions . (((label . "Q1") (question . "?") (allow_other . nil)))))
               0)))

(ert-deftest triage-card-test-option-task ()
  "The option label picks the task."
  (should (equal (triage-card-option-task "Investigate + fix it") "fix"))
  (should (equal (triage-card-option-task "investigate and fix") "fix"))
  (should (equal (triage-card-option-task " investigate") "investigate"))
  (should (equal (triage-card-option-task "Fix it") "act"))
  (should (equal (triage-card-option-task "Skip") "act"))
  (should (equal (triage-card-option-task "Do as recommended") "act")))

(ert-deftest triage-card-test-rec-index-and-sorted-options ()
  "Recommended options sort first and keep their original index."
  (let ((options '(((label . "A")) ((label . "B") (recommended . t)) ((label . "C")))))
    (should (= (triage-card-rec-index options) 1))
    (let ((sorted (triage-card-sorted-options options)))
      (should (equal (mapcar #'car sorted) '(1 0 2)))
      (should (equal (alist-get 'label (cdr (car sorted))) "B"))))
  (should (= (triage-card-rec-index '(((label . "A")) ((label . "B")))) 0)))

(ert-deftest triage-card-test-source-name ()
  "The source name drops the window prefix and the leading emoji."
  (should (equal (triage-card-source-name
                  '((label . "bill:1 🦀 fix login · omp") (target . "bill:1.0")))
                 "fix login"))
  (should (equal (triage-card-source-name '((label . "") (cwd . "/home/u/proj/")))
                 "proj"))
  (should (equal (triage-card-source-name '((label . "") (uri . "ompsdk://session/x")))
                 "ompsdk://session/x"))
  (should (equal (triage-card-source-name '()) "unknown")))

(ert-deftest triage-card-test-directory ()
  "The home directory prefix becomes a tilde."
  (should (equal (triage-card-directory "/home/user/proj") "~/proj"))
  (should (equal (triage-card-directory "/Users/user") "~"))
  (should (equal (triage-card-directory "/opt/data") "/opt/data")))

(ert-deftest triage-card-test-age ()
  "Age reads as now, minutes, hours or days with floor division."
  (let ((now 10000000000))
    (should (equal (triage-card-age (- now 30000) now) "now"))
    (should (equal (triage-card-age (- now 60000) now) "1m"))
    (should (equal (triage-card-age (- now (* 5 60000)) now) "5m"))
    (should (equal (triage-card-age (- now (* 3 3600000)) now) "3h"))
    (should (equal (triage-card-age (- now (* 2 86400000)) now) "2d"))))

(ert-deftest triage-card-test-effort-levels ()
  "Effort levels come from the model, or from the catalog when it has none."
  (should-not (triage-card-effort-levels triage-card-test--catalog "m"))
  (should (equal (triage-card-effort-levels triage-card-test--catalog "n")
                 '("low" "high")))
  (should (equal (triage-card-effort-levels triage-card-test--catalog "p")
                 '("max")))
  (should (equal (triage-card-effort-levels triage-card-test--catalog "gone")
                 '("low" "high"))))

(ert-deftest triage-card-test-swipe-status ()
  "A done swipe shows its reason, and other swipes show their action."
  (should (equal (triage-card-swipe-status '((action . "done") (reason . "launched %5"))
                                           "queued")
                 "done (launched %5)"))
  (should (equal (triage-card-swipe-status '((action . "done")) "queued") "done"))
  (should (equal (triage-card-swipe-status '((action . "skipped")) "queued") "skipped"))
  (should (equal (triage-card-swipe-status nil "queued") "queued")))

(ert-deftest triage-card-test-swipe-details ()
  "Swipe details join the option label, the text and the note."
  (let ((card '((id . "f") (kind . "finding") (title . "T")
                (options . (((label . "Do as recommended"))
                            ((label . "Investigate first")))))))
    (should (equal (triage-card-swipe-details
                    card '((option . 1) (text . "Investigate first")))
                   "Investigate first"))
    (should (equal (triage-card-swipe-details
                    card '((option . 0) (text . "Custom") (note . "ok")))
                   "Do as recommended · Custom · Note: ok"))))

(ert-deftest triage-card-test-result-message ()
  "Result messages name the action and end with the card title."
  (let ((finding '((id . "f") (kind . "finding") (title . "T")))
        (info '((id . "i") (kind . "info") (title . "T"))))
    (should (equal (triage-card-result-message
                    finding "dispatch-new" '((mode . "goal") (task . "fix")))
                   "Fixing · T"))
    (should (equal (triage-card-result-message
                    finding "dispatch-new" '((mode . "goal") (task . "act")))
                   "Acting · T"))
    (should (equal (triage-card-result-message
                    finding "dispatch-new" '((mode . "goal") (task . "investigate")))
                   "Investigating · T"))
    (should (equal (triage-card-result-message
                    finding "dispatch-new" '((mode . "plan") (task . "act")))
                   "Planning · T"))
    (should (equal (triage-card-result-message finding "skip" nil) "Skipped · T"))
    (should (equal (triage-card-result-message finding "close" '((note . :null)))
                   "Closed · T"))
    (should (equal (triage-card-result-message finding "report" nil)
                   "Requested report · T"))
    (should (equal (triage-card-result-message finding "restore" nil)
                   "Restoring run · T"))
    (should (equal (triage-card-result-message finding "cli" nil)
                   "Opened in CLI · T"))
    (should (equal (triage-card-result-message finding "later" '((minutes . 25)))
                   "Later 25 minutes · T"))
    (should (equal (triage-card-result-message
                    info "answer" '((option . :null) (text . :null) (note . :null)))
                   "Acknowledged · T"))
    (should (equal (triage-card-result-message info "next-prompt" nil)
                   "Sent next prompt · T"))))

(ert-deftest triage-card-test-sort-priority-then-created ()
  "Cards sort by priority, then by created time."
  (let* ((low '((id . "b") (priority . 3) (created_ms . 100)))
         (new '((id . "a") (priority . 1) (created_ms . 900)))
         (old '((id . "c") (priority . 1) (created_ms . 50)))
         (input (list low new old)))
    (should (equal (triage-card-test--ids (triage-card-sort input)) '("c" "a" "b")))
    (should (equal (triage-card-test--ids input) '("b" "a" "c")))))

(ert-deftest triage-card-test-less-p-defaults-and-id-tie ()
  "Missing priority counts as 5 and missing created time as 0."
  (should (triage-card-less-p '((id . "a") (priority . 4)) '((id . "b"))))
  (should-not (triage-card-less-p '((id . "b")) '((id . "a") (priority . 4))))
  (should (triage-card-less-p '((id . "a")) '((id . "b") (priority . 5))))
  (should (equal (triage-card-test--ids
                  (triage-card-sort '(((id . "y")) ((id . "x")))))
                 '("x" "y"))))

(ert-deftest triage-card-test-counts ()
  "Counts tally cards by kind."
  (let ((counts (triage-card-counts '(((kind . "ask")) ((kind . "finding"))
                                      ((kind . "finding")) ((kind . "info"))))))
    (should (= (alist-get 'ask counts) 1))
    (should (= (alist-get 'plan counts) 0))
    (should (= (alist-get 'finding counts) 2))
    (should (= (alist-get 'info counts) 1))))

(ert-deftest triage-card-test-action-keys-are-unique ()
  "Every action row has its own key, so the keymap cannot collide."
  (let ((keys (mapcar (lambda (row) (plist-get (cdr row) :key)) triage-card-actions)))
    (should (= (length keys) (length (delete-dups (copy-sequence keys)))))))

(ert-deftest triage-card-test-choice-keys-are-mnemonic ()
  "Choice prompts take one mnemonic key per label, unique across labels."
  (should (equal (triage-card-choice-keys (mapcar #'cadr triage-card-modes))
                 '(?g ?p ?P)))
  (should (equal (triage-card-choice-keys
                  (mapcar #'cadr triage-card-modes)
                  (mapcar (lambda (row) (nth 3 row)) triage-card-modes))
                 '(?g ?P ?p)))
  (should (equal (triage-card-choice-keys (mapcar #'cadr triage-card-tasks))
                '(?i ?f ?a)))
  (should (equal (triage-card-choice-keys '("Default" "omp" "ompsdk"))
                 '(?d ?o ?O)))
  (should (equal (triage-card-choice-keys
                  '("Default (omp default)" "auto" "off" "minimal"
                    "low" "medium" "high" "xhigh" "max"))
                 '(?d ?a ?o ?m ?l ?M ?h ?x ?A))))

(ert-deftest triage-card-test-list-keys-and-choice-p ()
  "Priority 5 groups by source, findings by source and title, choice cards by options."
  (let ((p5 '((kind . "info") (priority . 5) (source . ((uri . "u://x")))))
        (finding '((kind . "finding") (title . "T") (source . ((uri . "u://x")))))
        (record '((kind . "finding") (record_only . t) (title . "T")
                  (source . ((uri . "u://x")))))
        (plain '((kind . "info") (priority . 3) (source . ((uri . "u://x")))))
        (choice '((kind . "info") (title . "Allow?")
                  (options . (((label . "Allow once")) ((label . "Reject"))))))
        (single '((kind . "info") (options . (((label . "Only")))))))
    (should (equal (triage-card-list-key p5) "u://x"))
    (should (equal (triage-card-list-key finding) '(finding "u://x" . "T")))
    (should-not (triage-card-list-key record))
    (should-not (triage-card-list-key plain))
    (should (triage-card-choice-p choice))
    (should-not (triage-card-choice-p single))
    (should (equal (triage-card-result-message choice "answer" '((option . 0)))
                   "Sent Allow once · Allow?"))))

(provide 'triage-card-test)
;;; triage-card-test.el ends here
