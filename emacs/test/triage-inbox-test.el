;;; triage-inbox-test.el --- ERT tests for deck navigation -*- lexical-binding: t; -*-

;;; Commentary:
;; Tests for the Emacs inbox's position after local card actions.

;;; Code:
(require 'ert)
(require 'triage-inbox)
(require 'triage-history)

(ert-deftest triage-inbox-test-own-action-keeps-the-next-card-in-place ()
  "Removing the shown card keeps the next card at the same deck position."
  (with-temp-buffer
    (triage-inbox-mode)
    (let* ((first '((id . "c1") (kind . "info") (title . "First")))
           (second '((id . "c2") (kind . "info") (title . "Second")))
           (third '((id . "c3") (kind . "info") (title . "Third")))
           (triage-queue-cards (list first second third))
           (triage-queue--inflight (make-hash-table :test #'equal)))
      (setq triage-inbox--idx 1
            triage-inbox--shown-id "c2"
            triage-inbox--shown-card second
            triage-inbox--ids (mapcar (lambda (card) (alist-get 'id card)) (list first second third)))
      (puthash "c2" t triage-queue--inflight)
      (setq triage-queue-cards (list first third))
      (cl-letf (((symbol-function 'triage-inbox--render) #'ignore))
        (triage-inbox--apply))
      (should (= triage-inbox--idx 1)))))

(ert-deftest triage-inbox-test-peek-without-a-size-wraps ()
  "A peek with no screen size wraps its lines."
  (with-temp-buffer
    (triage-peek-mode)
    (triage-peek--show '((text . "x") (state . "waiting") (width . 0) (height . 0)))
    (should-not truncate-lines)
    (triage-peek--show '((text . "x") (state . "waiting") (width . 80) (height . 24)))
    (should truncate-lines)))

  (ert-deftest triage-inbox-test-later-defers-25-minutes-without-asking ()
  "Later defers the shown card for 25 minutes and asks nothing."
  (with-temp-buffer
    (triage-inbox-mode)
    (let ((card '((id . "c1") (kind . "info") (title . "First")))
          sent)
      (setq triage-inbox--shown-card card)
      (cl-letf (((symbol-function 'read-multiple-choice)
                 (lambda (&rest _) (error "Later asked for a choice")))
                ((symbol-function 'triage-queue-act)
                 (lambda (shown verb body)
                   (setq sent (list (alist-get 'id shown) verb body))
                   t)))
        (triage-inbox-later))
      (should (equal sent '("c1" "later" ((minutes . 25))))))))

(defun triage-inbox-test--arrival (shown)
  "Return deck ids after an urgent card joins six while SHOWN is shown."
  (let* ((deck (mapcar (lambda (n)
                         `((id . ,(format "p3-%d" n)) (kind . "info")
                           (priority . 3) (created_ms . ,n)))
                       (number-sequence 1 6)))
         (triage-queue-cards deck)
         (triage-queue-shown-id shown)
         (triage-queue--inflight (make-hash-table :test #'equal))
         (triage-queue--drafts (make-hash-table :test #'equal))
         (triage-queue-update-hook nil)
         triage-queue-counts triage-queue-version triage-queue-initialized
         triage-queue-unreachable-since)
    (triage-queue--apply
     `((cards . ,(append deck '(((id . "urgent") (kind . "info")
                                 (priority . 1) (created_ms . 9)))))))
    (mapcar (lambda (card) (alist-get 'id card)) triage-queue-cards)))

(ert-deftest triage-inbox-test-arrival-enters-fifth ()
  "A higher-priority arrival enters fifth when the top card is shown."
  (should (equal (triage-inbox-test--arrival "p3-1")
                 '("p3-1" "p3-2" "p3-3" "p3-4" "urgent" "p3-5" "p3-6"))))

(defun triage-inbox-test--queue (cards)
  "Apply CARDS as one queue response and return the deck and hidden ids."
  (let* ((triage-queue-cards nil)
         (triage-queue-hidden nil)
         (triage-queue-status nil)
         (triage-queue-shown-id nil)
         (triage-queue--inflight (make-hash-table :test #'equal))
         (triage-queue--drafts (make-hash-table :test #'equal))
         (triage-queue-update-hook nil)
         triage-queue-counts triage-queue-version triage-queue-initialized
         triage-queue-unreachable-since)
    (triage-queue--apply `((cards . ,cards)))
    (list (mapcar (lambda (card) (alist-get 'id card)) triage-queue-cards)
          (mapcar (lambda (card) (alist-get 'id card)) triage-queue-hidden))))

(defun triage-inbox-test--report (id task status &optional action)
  "Return an info card with ID, Star TASK and STATUS, and ACTION when given."
  `((id . ,id) (kind . "info") (priority . 3) (created_ms . 1)
    (status . ,status) (title . "Done: report")
    (source . ((uri . ,(format "ompsdk://session/%s" id))))
    (star . ((task . ,task) (action . ,action)))))

(ert-deftest triage-inbox-test-reading-list-card-stays-in-deck ()
  "A priority 5 card stays in the deck with the other cards."
  (should (equal (triage-inbox-test--queue
                  `(((id . "rl") (kind . "info") (priority . 5) (created_ms . 1))
                    ((id . "p3") (kind . "info") (priority . 3) (created_ms . 2))))
                 '(("p3" "rl") ()))))

(ert-deftest triage-inbox-test-finished-fix-report-stays-in-deck ()
  "A complete Plan into + Fix report with no open step stays in the deck."
  (should (equal (triage-inbox-test--queue
                  (list (triage-inbox-test--report "r1" "Plan into + Fix: a" "complete")))
                 '(("r1") ()))))

(ert-deftest triage-inbox-test-report-with-open-step-stays-in-deck ()
  "A finished report that names a next step stays in the deck."
  (should (equal (triage-inbox-test--queue
                  (list (triage-inbox-test--report "r1" "Plan into + Act: a" "complete" "Ship it")))
                 '(("r1") ()))))

(ert-deftest triage-inbox-test-report-with-queued-agent-question-stays-in-deck ()
  "A finished report stays in the deck while its session queues a question."
  (should (equal (triage-inbox-test--queue
                  (list (triage-inbox-test--report "r1" "Plan into + Fix: a" "complete")
                        '((id . "q1") (kind . "ask") (priority . 2) (created_ms . 3)
                          (source . ((uri . "ompsdk://session/r1"))))))
                 '(("q1" "r1") ()))))

(ert-deftest triage-inbox-test-finished-reports-follow-the-plan-into-rule ()
  "A Plan into report counts as finished, an investigation does not, and old cards do."
  (let ((triage-queue-cards
         (list (triage-inbox-test--report "new" "Plan into: a" "complete")
               (triage-inbox-test--report "investigate" "Plan into + Investigate: a" "complete")
               (triage-inbox-test--report "fix" "Plan into + Fix: a" "complete")
               (triage-inbox-test--report "act" "Plan into + Act: a" "complete")))
        (triage-queue-hidden nil))
    (should (equal (mapcar (lambda (card) (alist-get 'id card))
                           (triage-queue-finished))
                   '("new" "fix" "act")))))

(ert-deftest triage-inbox-test-filter-keeps-the-deck-to-one-status ()
  "A status filter holds back the cards of other statuses."
  (let ((triage-inbox-test--queue
         (lambda (cards)
           (let* ((triage-queue-status nil)
                  (triage-queue-cards nil)
                  (triage-queue-hidden nil)
                  (triage-queue--inflight (make-hash-table :test #'equal))
                  (triage-queue-update-hook nil))
             (triage-queue--apply `((cards . ,cards)))
             (triage-queue--filter "Complete")
             (list (mapcar (lambda (card) (alist-get 'id card)) triage-queue-cards)
                   (mapcar (lambda (card) (alist-get 'id card)) triage-queue-hidden))))))
    (pcase-let ((`(,deck ,hidden) (funcall triage-inbox-test--queue
                                         (list (triage-inbox-test--report "r1" "Plan into + Fix: a" "complete")
                                               '((id . "s1") (kind . "info") (priority . 3)
                                                 (status . "step-open") (created_ms . 2))))))
      (should (equal deck '("r1")))
      (should (equal hidden '("s1"))))))

(ert-deftest triage-inbox-test-arrival-stays-four-places-below-the-shown-card ()
  "An arrival enters four places below a card deep in the deck."
  (should (equal (triage-inbox-test--arrival "p3-3")
                 '("p3-1" "p3-2" "p3-3" "p3-4" "p3-5" "p3-6" "urgent"))))

(defmacro triage-inbox-test--with-deck (cards &rest body)
  "Run BODY in a triage deck showing the first of CARDS."
  (declare (indent 1))
  `(let* ((triage-queue-cards ,cards)
          (triage-queue-shown-id nil)
          (triage-queue--inflight (make-hash-table :test #'equal))
          (triage-queue--drafts (make-hash-table :test #'equal))
          (triage-queue--advance nil)
          (triage-queue--remote-until 0.0)
          (triage-queue-update-hook (list #'triage-inbox--on-update))
          (now 1000.0)
          (sent nil)
          (buffer (get-buffer-create "*triage*")))
     (with-current-buffer buffer
       (triage-inbox-mode)
       (setq triage-inbox--shown-card (car triage-queue-cards)
             triage-inbox--shown-id (alist-get 'id triage-inbox--shown-card)
             triage-inbox--ids (mapcar (lambda (card) (alist-get 'id card)) triage-queue-cards)
             triage-queue-shown-id triage-inbox--shown-id)
       (unwind-protect
           (cl-letf (((symbol-function 'float-time) (lambda (&optional _) now))
                     ((symbol-function 'triage-api-request)
                      (lambda (_method path &rest _) (push path sent)))
                     ((symbol-function 'triage-inbox--render)
                      (lambda ()
                        (setq triage-inbox--shown-card (nth triage-inbox--idx triage-queue-cards)
                              triage-inbox--shown-id (alist-get 'id triage-inbox--shown-card)
                              triage-queue-shown-id triage-inbox--shown-id))))
             ,@body)
         (kill-buffer buffer)))))

(ert-deftest triage-inbox-test-filter-hiding-the-shown-card-says-nothing ()
  "A filter change that hides the shown card shows the first card without a message."
  (triage-inbox-test--with-deck
      (list (triage-inbox-test--report "r1" "Plan into + Fix: a" "complete")
            '((id . "s1") (kind . "info") (priority . 3) (status . "step-open") (title . "Step")))
    (setq triage-inbox--idx 1
          triage-inbox--shown-card (nth 1 triage-queue-cards)
          triage-inbox--shown-id "s1"
          triage-queue-shown-id "s1")
    (let (messages)
      (cl-letf (((symbol-function 'message)
                 (lambda (format-string &rest args)
                   (push (apply #'format format-string args) messages))))
        (triage-queue--filter "Complete")
        (triage-inbox--apply))
      (should (equal triage-inbox--shown-id "r1"))
      (should (equal triage-inbox--idx 0))
      (should (= triage-queue--remote-until 0.0))
      (should-not (cl-find-if (lambda (message) (string-prefix-p "Handled elsewhere" message))
                              messages)))))

(ert-deftest triage-inbox-test-close-finished-closes-only-the-finished-on-show ()
  "Close finished closes a report and leaves a priority 5 card on show."
  (triage-inbox-test--with-deck
      (list '((id . "wait") (kind . "finding") (priority . 2) (title . "Wait"))
            (triage-inbox-test--report "r1" "Plan into + Fix: a" "complete")
            '((id . "rl") (kind . "info") (priority . 5) (title . "Read")))
    (let ((sent nil) bodies)
      (cl-letf (((symbol-function 'triage-queue-refresh) (lambda () (push "refresh" sent)))
                ((symbol-function 'triage-api-request)
                 (lambda (_method path &rest args)
                   (push path sent)
                   (push (plist-get args :body) bodies)
                   (funcall (plist-get args :then) nil))))
        (triage-queue-close-finished))
      (should (equal (reverse sent) '("/v1/cards/r1/close" "refresh")))
      (should (equal (reverse bodies) '(nil))))
    (should (equal (mapcar (lambda (card) (alist-get 'id card)) triage-queue-cards) '("wait" "rl")))))

(ert-deftest triage-inbox-test-skip-right-after-close-leaves-the-next-card ()
  "A Skip within half a second of Close leaves the card that moved in."
  (triage-inbox-test--with-deck
      (list '((id . "campaign") (kind . "info") (title . "Campaign")
              (source . ((pane . "%1"))))
            '((id . "hire") (kind . "info") (title . "Hire"))
            '((id . "grind") (kind . "info") (title . "Grind")))
    (triage-inbox-close)
    (triage-inbox-skip)
    (should (equal triage-inbox--shown-id "hire"))
    (should (equal sent '("/v1/cards/campaign/close")))
    (setq now (+ now 0.5))
    (triage-inbox-skip)
    (should (equal sent '("/v1/cards/hire/skip" "/v1/cards/campaign/close")))))

(ert-deftest triage-inbox-test-repeated-acknowledge-clears-a-run ()
  "Acknowledge pressed again at once acknowledges the card that moved in."
  (triage-inbox-test--with-deck
      (list '((id . "a") (kind . "info") (title . "A"))
            '((id . "b") (kind . "info") (title . "B"))
            '((id . "c") (kind . "info") (title . "C")))
    (triage-inbox-acknowledge)
    (triage-inbox-acknowledge)
    (should (equal sent '("/v1/cards/b/answer" "/v1/cards/a/answer")))
    (should (equal triage-inbox--shown-id "c"))))

(ert-deftest triage-inbox-test-remote-swap-guards-actions ()
  "A card handled elsewhere blocks actions on the card that moves in."
  (triage-inbox-test--with-deck
      (list '((id . "old") (kind . "info") (title . "Old"))
            '((id . "new") (kind . "info") (title . "New")))
    (setq triage-queue-cards (cdr triage-queue-cards))
    (triage-inbox--apply)
    (should (= triage-queue--remote-until 1000.5))
    (should-not (triage-queue-act (car triage-queue-cards) "skip" nil))
    (should (equal sent nil))))
(defun triage-inbox-test--show-in (window buffer)
  "Show BUFFER in WINDOW and run the window hooks as Emacs 31 redisplay does.
Emacs 31 runs the `window-buffer-change-functions' of the buffer that
WINDOW leaves, those of BUFFER and the `window-size-change-functions' of
BUFFER in that order, each with its own buffer current.  An error in one
function is reported and the rest still run."
  (let ((old (window-buffer window)))
    (set-window-buffer window buffer)
    (pcase-dolist (`(,hook . ,owner)
                   `((window-buffer-change-functions . ,old)
                     (window-buffer-change-functions . ,buffer)
                     (window-size-change-functions . ,buffer)))
      (with-current-buffer owner
        (when (local-variable-p hook)
          (dolist (fn (symbol-value hook))
            (unless (eq fn t)
              (with-demoted-errors "Window hook error: %S"
                (funcall fn window)))))))))

(ert-deftest triage-inbox-test-buffer-taking-the-deck-window-keeps-its-text ()
  "A buffer that takes the deck's window keeps its own text.
Emacs 31 runs the deck's window hooks for a window that leaves it.  A
deck redraw there would replace the text of the New session sheet."
  (let ((triage-queue-cards nil)
        (window (selected-window))
        (deck (get-buffer-create "*triage*"))
        (next (generate-new-buffer " *triage-test next*")))
    (unwind-protect
        (progn
          (with-current-buffer deck
            (triage-inbox-mode)
            (triage-inbox--render))
          (with-current-buffer next
            (insert "Prompt text"))
          (triage-inbox-test--show-in window deck)
          (triage-inbox-test--show-in window next)
          (should (equal (with-current-buffer next (buffer-string))
                         "Prompt text")))
      (kill-buffer deck)
      (kill-buffer next))))

(ert-deftest triage-inbox-test-buffer-taking-a-view-window-gets-no-margins ()
  "A buffer that takes the window of a Triage view gets no side margins."
  (let ((window (selected-window))
        (next (generate-new-buffer " *triage-test next*")))
    (unwind-protect
        (dolist (mode '(triage-inbox-mode triage-launch-mode triage-context-mode))
          (let ((view (generate-new-buffer " *triage-test view*")))
            (unwind-protect
                (progn
                  (with-current-buffer view
                    (funcall mode))
                  (triage-inbox-test--show-in window view)
                  (triage-inbox-test--show-in window next)
                  (should (equal (window-margins window) '(nil))))
              (kill-buffer view))))
      (kill-buffer next))))

(ert-deftest triage-inbox-test-empty-uninitialized-queue-shows-loading ()
  "An empty uninitialized queue shows loading until initialization completes."
  (let ((triage-queue-cards nil)
        (triage-queue-shown-id nil)
        (triage-queue-connection 'connecting)
        (triage-queue-initialized nil))
    (with-temp-buffer
      (triage-inbox-mode)
      (triage-inbox--render)
      (should (string-match-p "Loading inbox…" (buffer-string)))
      (should-not (string-match-p "Inbox zero" (buffer-string)))
      (setq triage-queue-initialized t)
      (triage-inbox--render)
      (should (string-match-p "Inbox zero" (buffer-string)))
      (should-not (string-match-p "Loading inbox…" (buffer-string))))))

(ert-deftest triage-inbox-test-client-unlike-the-daemon-build-says-so ()
  "A daemon built from other client code puts a warning above the deck.
A daemon that names no client hash, as an older build, warns nothing."
  (let ((triage-queue-cards nil)
        (triage-queue-shown-id nil)
        (triage-queue-counts nil)
        (triage-queue-version nil)
        (triage-queue-connection 'connecting)
        (triage-queue-initialized nil)
        (triage-queue-unreachable-since nil)
        (triage-queue--retry-delay 1)
        (triage-queue-client-stale nil)
        (triage-queue-update-hook nil))
    (with-temp-buffer
      (triage-inbox-mode)
      (pcase-dolist (`(,built . ,warned)
                     `(("0000" . t) (,triage-api-client-sha . nil) (nil . nil)))
        (triage-queue--apply `((cards) (version . 1)
                               ,@(and built `((emacs . ,built)))))
        (triage-inbox--render)
        (should (eq warned (and (string-match-p "Client differs from the daemon"
                                                (buffer-string))
                                t)))))))

(ert-deftest triage-inbox-test-warning-follows-the-flag-on-the-same-card ()
  "The stale warning comes and goes while the deck keeps showing one card."
  (let ((triage-queue-cards nil)
       (triage-queue-hidden nil)
       (triage-queue-status nil)
        (triage-queue-shown-id nil)
        (triage-queue-counts nil)
        (triage-queue-version nil)
        (triage-queue-connection 'connecting)
        (triage-queue-initialized nil)
        (triage-queue--retry-delay 1)
        (triage-queue-client-stale nil)
        (triage-queue--drafts (make-hash-table :test #'equal))
        (triage-queue-update-hook '(triage-inbox--on-update))
        (deck (get-buffer-create "*triage*")))
    (unwind-protect
        (with-current-buffer deck
          (triage-inbox-mode)
          (pcase-dolist (`(,built . ,warned)
                         `((,triage-api-client-sha . nil) ("0000" . t)
                           (,triage-api-client-sha . nil)))
            (triage-queue--apply
             `((cards ((id . "same") (kind . "info") (title . "Same card")
                       (body . "Text") (priority . 3)))
               (version . 1) (emacs . ,built)))
            (should (equal triage-inbox--shown-id "same"))
            (should (eq warned (and (string-match-p "Client differs from the daemon"
                                                    (buffer-string))
                                    t)))))
      (kill-buffer deck))))

(ert-deftest triage-inbox-test-stale-client-reloads-once-its-files-match ()
  "A stale client reloads when its files match the daemon, once per build."
  (let ((disk "old")
        (reloads 0)
        (triage-queue--reload-tried nil)
        (triage-queue-cards nil)
       (triage-queue-hidden nil)
       (triage-queue-status nil)
        (triage-queue-counts nil)
        (triage-queue-version nil)
        (triage-queue-connection 'connecting)
        (triage-queue-initialized nil)
        (triage-queue--retry-delay 1)
        (triage-queue-client-stale nil)
        (triage-queue-update-hook nil))
    (cl-letf (((symbol-function 'triage-api-client-hash)
               (lambda (_dir) (or disk (signal 'file-missing '("gone")))))
              ((symbol-function 'run-with-idle-timer)
               (lambda (_secs _repeat function &rest _)
                 (should (eq function #'triage-queue--reload))
                 (setq reloads (1+ reloads)))))
      (pcase-dolist (`(,on-disk ,built ,expected)
                     '(("old" "new" 0) (nil "new" 0) ("new" "new" 1)
                       ("new" "new" 1) ("newer" "newer" 2)))
        (setq disk on-disk)
        (triage-queue--apply `((cards) (version . 1) (emacs . ,built)))
        (should (= reloads expected)))
      (triage-queue--apply `((cards) (version . 1) (emacs . ,triage-api-client-sha)))
      (should (= reloads 2)))))

(ert-deftest triage-inbox-test-draft-of-an-older-shape-keeps-its-text ()
  "A draft made before `triage-draft' gained slots keeps its text and works."
  (let ((triage-queue--drafts (make-hash-table :test #'equal)))
    (puthash "a" (record 'triage-draft "My note" "" 2 nil) triage-queue--drafts)
    (triage-queue--update-drafts '(note other step answers))
    (let ((draft (gethash "a" triage-queue--drafts)))
      (should (equal (triage-draft-note draft) "My note"))
      (should (= (triage-draft-step draft) 2))
      (should-not (triage-draft-edit draft)))))


(ert-deftest triage-inbox-test-resize-does-not-draw-into-the-next-buffer ()
  "A window that changed buffer gets no deck text.
Emacs 31 runs the buffer-local size hook when a window changes buffer,
so the hook must ignore a window that no longer shows the deck."
  (let ((victim (generate-new-buffer " *triage-victim*"))
        (deck (generate-new-buffer " *triage-deck*"))
        (window (selected-window))
        (previous (window-buffer (selected-window))))
    (unwind-protect
        (progn
          (with-current-buffer victim (insert "sentinel"))
          (set-window-buffer window victim)
          (with-current-buffer deck
            (triage-inbox-mode)
            (setq triage-inbox--width 1)
            (triage-inbox--resized window))
          (with-current-buffer victim
            (should (equal (buffer-string) "sentinel"))))
      (set-window-buffer window previous)
      (dolist (buffer (list victim deck))
        (with-current-buffer buffer (set-buffer-modified-p nil))
        (kill-buffer buffer)))))

(defconst triage-inbox-test--draft-card
  '((id . "lf-1.v1") (kind . "finding") (record_only . t)
    (title . "Pat: send this reply?")
    (options . (((label . "Send") (recommended . t)
                 (draft . "Hi Pat, here is the plan."))
                ((label . "Skip")))))
  "A record-only card whose Send option carries a draft.")

(ert-deftest triage-inbox-test-saved-edit-goes-out-with-its-option ()
  "E opens the option's draft, a save keeps the edit, and Send posts it.
The edit goes out as the answer's `draft', apart from Your text."
  (let* ((card triage-inbox-test--draft-card)
         (triage-queue-cards (list card))
         (triage-queue-shown-id nil)
         (triage-queue--inflight (make-hash-table :test #'equal))
         (triage-queue--drafts (make-hash-table :test #'equal))
         (triage-queue--advance nil)
         (triage-queue--remote-until 0.0)
         (triage-queue-update-hook nil)
         (posted nil)
         (deck (get-buffer-create "*triage*")))
    (unwind-protect
        (with-current-buffer deck
          (triage-inbox-mode)
          (setq triage-inbox--shown-card card
                triage-inbox--shown-id "lf-1.v1")
          (cl-letf (((symbol-function 'triage-api-request)
                     (lambda (_method path &rest args)
                       (push (cons path (plist-get args :body)) posted)))
                    ((symbol-function 'triage-inbox--render) #'ignore))
            (save-window-excursion (triage-inbox-edit-draft))
            (let ((editor (triage-inbox--edit-buffer "lf-1.v1")))
              (with-current-buffer editor
                (should (equal (buffer-string) "Hi Pat, here is the plan."))
                (erase-buffer)
                (insert "Hello Pat, edited by Nick.\n")
                (triage-edit-save)
                (should-not (buffer-modified-p)))
              (kill-buffer editor))
            (should (equal (triage-draft-edit (triage-queue-draft card))
                           "Hello Pat, edited by Nick."))
            (triage-inbox--pick card 0)
            (should (equal posted
                           '(("/v1/cards/lf-1.v1/answer"
                              (option . 0) (text . :null) (note . :null)
                              (draft . "Hello Pat, edited by Nick.")))))))
      (kill-buffer deck))))

(ert-deftest triage-inbox-test-digits-tick-rows-and-ret-sends-them ()
  "On a multi-select question a digit ticks a row and RET answers with the ticks.
The rows start from the recommended ones, and a question can go out with
none ticked."
  (let* ((card '((id . "ask-1") (kind . "ask") (title . "Extras")
                 (questions . (((label . "Extras") (question . "Which extras?") (multi . t)
                                (options . (((label . "Renata") (recommended . t))
                                            ((label . "Megan"))
                                            ((label . "Prints")))))
                               ((label . "Days") (question . "Which days?") (multi . t)
                                (options . (((label . "Mon")) ((label . "Tue")))))))))
         (triage-queue-cards (list card))
         (triage-queue-shown-id nil)
         (triage-queue--inflight (make-hash-table :test #'equal))
         (triage-queue--drafts (make-hash-table :test #'equal))
         (triage-queue--checked (make-hash-table :test #'equal))
         (triage-queue--advance nil)
         (triage-queue--remote-until 0.0)
         (triage-queue-update-hook nil)
         (posted nil))
    (with-temp-buffer
      (triage-inbox-mode)
      (setq triage-inbox--shown-card card
            triage-inbox--shown-id "ask-1")
      (cl-letf (((symbol-function 'triage-api-request)
                 (lambda (_method path &rest args)
                   (push (cons path (plist-get args :body)) posted)))
                ((symbol-function 'triage-inbox--render) #'ignore))
        (dolist (row '(2 0 1)) (triage-inbox--pick card row))
        (triage-inbox--primary card)
        (triage-inbox--primary card)
        (should-not posted)
        (triage-inbox--primary card)
        (should (equal posted
                       '(("/v1/cards/ask-1/answer"
                          (answers . [((options . [1 2])) ((options . []))])
                          (note . :null)))))))))

(ert-deftest triage-inbox-test-edit-of-a-card-that-left-the-queue-is-kept ()
  "An edit whose card left the queue stays in its buffer, or on the kill ring."
  (let* ((card triage-inbox-test--draft-card)
         (triage-queue-cards nil)
         (triage-queue--inflight (make-hash-table :test #'equal))
         (triage-queue--drafts (make-hash-table :test #'equal))
         (triage-queue-update-hook nil)
         (triage-queue-connection 'connecting)
         (triage-queue--retry-delay 1)
         triage-queue-counts triage-queue-version triage-queue-initialized
         triage-queue-unreachable-since triage-queue-client-stale
         (kill-ring nil)
         (kill-ring-yank-pointer nil)
         (interprogram-cut-function nil)
         (editor (generate-new-buffer " *triage edit test*")))
    (unwind-protect
        (progn
          (with-current-buffer editor
            (triage-edit-mode)
            (setq triage-edit--card "lf-1.v1")
            (insert "Hello Pat, edited by Nick.")
            (should-error (triage-edit-save) :type 'user-error)
            (should (equal (buffer-string) "Hello Pat, edited by Nick.")))
          (setf (triage-draft-edit (triage-queue-draft card)) "Hello Pat, edited by Nick.")
          (triage-queue--apply '((cards) (version . 2)))
          (should (equal (car kill-ring) "Hello Pat, edited by Nick."))
          (should-not (gethash "lf-1.v1" triage-queue--drafts)))
      (with-current-buffer editor (set-buffer-modified-p nil))
      (kill-buffer editor))))

(defun triage-inbox-test--tall-card (id lines &optional action)
  "Return a finding card ID whose Situation is LINES lines long.
Its Action section holds the text ACTION above two options."
  `((id . ,id) (kind . "finding") (title . ,id)
    (star . ((situation . ,(mapconcat (lambda (n) (format "- Line %d" n))
                                      (number-sequence 1 lines) "\n"))
             ,@(and action `((action . ,action)))))
    (options . (((label . "Send") (recommended . t)) ((label . "Skip"))))))

(defmacro triage-inbox-test--with-window (cards &rest body)
  "Run BODY in a deck with the first of CARDS drawn in the selected window.
BODY sees that window as `window' and the deck buffer as `deck'."
  (declare (indent 1))
  `(let* ((triage-queue-cards ,cards)
          (triage-queue-shown-id nil)
          (triage-queue--inflight (make-hash-table :test #'equal))
          (triage-queue--drafts (make-hash-table :test #'equal))
          (triage-queue-update-hook nil)
          (triage-queue-client-stale nil)
          (window (selected-window))
          (previous (window-buffer window))
          (deck (get-buffer-create "*triage*")))
     (unwind-protect
         (progn
           (set-window-buffer window deck)
           (with-current-buffer deck
             (triage-inbox-mode)
             (triage-inbox--render)
             ,@body))
       ;; Killing the deck deletes its pinned window, which is dedicated.
       (kill-buffer deck)
       (select-window window)
       (set-window-buffer window previous))))

(ert-deftest triage-inbox-test-tall-card-keeps-its-actions-on-screen ()
  "A card taller than its window shows its Action section in a window below.
The deck window hides that part, so the card shows it once."
  (triage-inbox-test--with-window (list (triage-inbox-test--tall-card "tall" 60))
    (let* ((pin (triage-inbox--pin-of window))
           (tail (and pin (window-start pin))))
      (should pin)
      (should (string-prefix-p "Action" (buffer-substring tail (point-max))))
      (should (<= 1 (cdr (window-text-pixel-size pin tail (point-max)))
                  (window-body-height pin t)))
      (should (= 0 (cdr (window-text-pixel-size window tail (point-max)))))
      (should (< 0 (cdr (window-text-pixel-size window (point-min) tail)))))))

(ert-deftest triage-inbox-test-card-that-fits-closes-the-pinned-window ()
  "Moving from a tall card to one that fits leaves the deck one window."
  (triage-inbox-test--with-window
      (list (triage-inbox-test--tall-card "tall" 60)
            (triage-inbox-test--tall-card "short" 2))
    (should (triage-inbox--pin-of window))
    (triage-inbox-next)
    (should (equal triage-inbox--shown-id "short"))
    (should (equal (get-buffer-window-list deck nil t) (list window)))))

(ert-deftest triage-inbox-test-long-action-pins-from-its-first-choice ()
  "An Action section too tall to pin whole is pinned from its first choice.
One whose choices are too tall as well is left to scroll with the card."
  (let ((text (lambda (lines)
                (mapconcat #'identity (make-list lines "Basis.") "\n\n"))))
    ;; This section fits the window and is taller than two thirds of it.
    (triage-inbox-test--with-window
        (list (triage-inbox-test--tall-card "long" 60 (funcall text 5)))
      (let ((pin (triage-inbox--pin-of window)))
        (should pin)
        (should (string-match-p "\\`[ \n]*1 Send"
                                (buffer-substring (window-start pin) (point-max))))))
    (triage-inbox-test--with-window
        (list `((options . ,(mapcar (lambda (n)
                                      `((label . ,(format "Choice %d" n))
                                        (description . ,(funcall text 2))))
                                    (number-sequence 1 8)))
                ,@(triage-inbox-test--tall-card "choices" 60)))
      (should (equal (get-buffer-window-list deck nil t) (list window))))))

(ert-deftest triage-inbox-test-key-in-the-pinned-window-runs-in-the-deck-window ()
  "A key pressed in the pinned window selects the deck window first.
A click leaves the pinned window selected, and so does marked text."
  (triage-inbox-test--with-window (list (triage-inbox-test--tall-card "tall" 60))
    (let ((pin (triage-inbox--pin-of window))
          (transient-mark-mode t))
      (select-window pin)
      (let ((last-command-event `(mouse-1 (,pin 1 (0 . 0) 0))))
        (run-hooks 'pre-command-hook))
      (should (eq (selected-window) pin))
      (let ((last-command-event ?j))
        (push-mark (point-max) t t)
        (run-hooks 'pre-command-hook)
        (should (eq (selected-window) pin))
        (deactivate-mark)
        (run-hooks 'pre-command-hook))
      (should (eq (selected-window) window)))))

(ert-deftest triage-inbox-test-quitting-the-deck-closes-its-pinned-window ()
  "Quitting the deck window leaves no window on the deck."
  (triage-inbox-test--with-window (list (triage-inbox-test--tall-card "tall" 60))
    (should (triage-inbox--pin-of window))
    (quit-window)
    (should-not (get-buffer-window-list deck nil t))))

(ert-deftest triage-inbox-test-wheel-over-the-pinned-window-scrolls-the-card ()
  "A wheel turned over the pinned window scrolls the deck window above it."
  (require 'mwheel)
  (triage-inbox-test--with-window (list (triage-inbox-test--tall-card "tall" 60))
    (let* ((pin (triage-inbox--pin-of window))
           (tail (window-start pin)))
      (triage-inbox-wheel `(wheel-down (,pin ,tail (0 . 0) 0)))
      (should (> (window-start window) (point-min)))
      (should (= (window-start pin) tail)))))

(ert-deftest triage-inbox-test-executor-default-names-the-daemon-executor ()
  "The execution model Default names the daemon's executor, else omp's smol role."
  (with-temp-buffer
    (triage-inbox-mode)
    (let* ((card '((id . "p1") (kind . "plan")))
           (triage-queue--drafts (make-hash-table :test #'equal))
           (catalog '((engine . "omp")
                      (default_executor . "provider/exec")
                      (models . (((selector . "provider/exec") (name . "Exec model"))))))
           offered)
      (setq triage-inbox--shown-card card
            triage-inbox--shown-id "p1")
      (cl-letf (((symbol-function 'triage-launch--with-catalog)
                 (lambda (_engine fn) (funcall fn catalog)))
                ((symbol-function 'triage-inbox--render) #'ignore)
                ((symbol-function 'completing-read)
                 (lambda (_prompt collection &rest _)
                   (setq offered (car collection))
                   offered)))
        (triage-inbox-executor)
        (should (equal offered "Default (Exec model)"))
        (setq catalog
              '((engine . "omp")
                (models . (((selector . "provider/exec") (name . "Exec model"))))))
        (triage-inbox-executor)
        (should (equal offered "Default (omp smol role)"))))))

(ert-deftest triage-context-test-recap-shows-facts-then-the-finished-recap ()
  "A running recap shows its facts, and the finished recap replaces them."
  (let* ((buffer (get-buffer-create "*triage context test*"))
         (views (list '((running . t) (body . "## Facts\n- Exit: none recorded") (error))
                      '((running . nil) (body . "## Recap\n- **Goal**: ship\n\n## Facts\n- Exit: none recorded") (error))))
         (timers nil))
    (unwind-protect
        (cl-letf (((symbol-function 'triage-api-request)
                   (lambda (_method _path &rest args)
                     (funcall (plist-get args :then) (pop views))))
                  ((symbol-function 'run-at-time)
                   (lambda (&rest args) (push args timers))))
          (with-current-buffer buffer
            (triage-context-mode)
            (setq triage-context--token 0))
          (triage-context--load buffer "done:%5:entry")
          (with-current-buffer buffer
            (should (string-match-p "Exit: none recorded" (buffer-string)))
            (should (string-match-p "Writing the recap…" (buffer-string))))
          (should timers)
          (apply (nth 2 (car timers)) (nthcdr 3 (car timers)))
          (with-current-buffer buffer
            (should (string-match-p "Goal" (buffer-string)))
            (should-not (string-match-p "Writing the recap…" (buffer-string)))))
      (kill-buffer buffer))))

(ert-deftest triage-history-test-lists-handled-rows-only ()
  "History lists handled rows and leaves finished queue cards in the deck."
  (with-temp-buffer
    (triage-history-mode)
    (let ((handled '((card . ((id . "h1") (kind . "ask") (title . "Handled ask")))
                     (swipe . ((action . "answer") (at_ms . 2000))))))
      (triage-history--show-body (current-buffer)
                                 `((cards . (,handled)) (today_count . 2)))
      (should (= (length tabulated-list-entries) 1))
      (let* ((entry (car tabulated-list-entries))
             (row (car entry)))
        (should (equal (alist-get 'id (alist-get 'card row)) "h1"))
        (should (equal (alist-get 'action (alist-get 'swipe row)) "answer"))))))
(ert-deftest triage-inbox-test-choice-card-picks-and-enter-does-nothing ()
  "A choice card sends an option index and Enter sends nothing."
  (triage-inbox-test--with-deck
      (list '((id . "perm") (kind . "info") (priority . 2) (title . "Allow run?")
              (options . (((label . "Allow once")) ((label . "Reject"))))))
    (let ((card (car triage-queue-cards)) acted)
      (should (triage-card-choice-p card))
      (should-not (triage-card-offers-p card 'ack 0))
      (should-not (triage-card-offers-p card 'later 0))
      (should-not (triage-card-quick card))
      (cl-letf (((symbol-function 'triage-queue-act)
                 (lambda (_card verb body) (setq acted (list verb body)) t)))
        (triage-inbox--primary card)
        (should-not acted)
        (triage-inbox--pick card 0)
        (should (equal acted '("answer" ((option . 0) (text . :null) (note . :null)))))))))

(ert-deftest triage-inbox-test-next-prompt-names-the-model-and-sends-a-switch ()
  "The next prompt names the session's model, and a prefix sends another."
  (triage-inbox-test--with-deck
      (list '((id . "c1") (kind . "info") (title . "Done")
              (source . ((pane . "%1")))))
    (let (prompts bodies)
      (cl-letf (((symbol-function 'triage-api-request-sync)
                 (lambda (_method path &rest _)
                   (if (string-suffix-p "/model" path)
                       '((model . "openai/gpt-x"))
                     '((models . (((selector . "openai/gpt-x") (name . "GPT X"))))))))
                ((symbol-function 'read-string)
                 (lambda (prompt &rest _) (push prompt prompts) "go"))
                ((symbol-function 'triage-launch--read-quick-model)
                 (lambda (label catalog)
                   (should (equal label "Current (GPT X)"))
                   (should (equal (alist-get 'default catalog) "openai/gpt-x"))
                   "anthropic/claude-smol"))
                ((symbol-function 'triage-queue-act)
                 (lambda (_card _verb body) (push body bodies) t)))
        (triage-inbox-next-prompt)
        (triage-inbox-next-prompt '(4)))
      (should (equal (reverse prompts)
                     '("Next prompt (openai/gpt-x): "
                       "Next prompt (anthropic/claude-smol): ")))
      (should (equal (reverse bodies)
                     '(((text . "go"))
                       ((text . "go") (model . "anthropic/claude-smol"))))))))

(ert-deftest triage-inbox-test-acknowledge-list-acknowledges-only-members ()
  "G acknowledges every priority 5 card in the shown list and no others."
  (triage-inbox-test--with-deck
      (list '((id . "a") (kind . "info") (priority . 5) (title . "One")
              (source . ((uri . "upwork://reading"))))
            '((id . "b") (kind . "info") (priority . 5) (title . "Two")
              (source . ((uri . "upwork://reading"))))
            '((id . "c") (kind . "info") (priority . 5) (title . "Three")
              (source . ((uri . "other://reading")))))
    (let ((paths nil))
      (cl-letf (((symbol-function 'triage-queue-refresh) #'ignore)
                ((symbol-function 'triage-api-request)
                 (lambda (_method path &rest args)
                   (push path paths)
                   (funcall (plist-get args :then) nil))))
        (triage-inbox-acknowledge-list))
      (should (equal (reverse paths) '("/v1/cards/a/answer" "/v1/cards/b/answer"))))))

(defun triage-inbox-test--two-gone-above (remove)
  "Return the shown card id after REMOVE takes two of five cards.
The deck shows the third card.  The first and third share a list."
  (triage-inbox-test--with-deck
      (mapcar (pcase-lambda (`(,id ,uri ,created))
                `((id . ,id) (kind . "info") (priority . 5) (created_ms . ,created)
                  (title . ,id) (source . ((uri . ,uri)))))
              '(("a" "test://list" 1) ("b" "test://b" 2) ("c" "test://list" 3)
                ("d" "test://d" 4) ("e" "test://e" 5)))
    (setq triage-inbox--idx 2)
    (triage-inbox--render)
    (funcall remove)
    triage-inbox--shown-id))

(ert-deftest triage-inbox-test-acknowledge-list-mid-deck-shows-the-next-card ()
  "Acknowledging a list with a member above shows the card after the shown one."
  (should (equal (triage-inbox-test--two-gone-above #'triage-inbox-acknowledge-list) "d")))

(ert-deftest triage-inbox-test-cards-handled-elsewhere-show-the-next-card ()
  "Cards that leave above and at the shown card show the one after it."
  (should (equal (triage-inbox-test--two-gone-above
                  (lambda ()
                    (setq triage-queue-cards
                          (seq-filter (lambda (card) (member (alist-get 'id card) '("b" "d" "e")))
                                      triage-queue-cards))
                    (run-hooks 'triage-queue-update-hook)))
                 "d")))

(ert-deftest triage-inbox-test-remind-posts-check-and-keeps-the-card ()
  "M posts the chosen check and minutes for a pending-verification card."
  (triage-inbox-test--with-deck
      (list '((id . "r1") (kind . "info") (status . "complete-pending-verification")
              (title . "Report") (checks . ("check one" "check two"))))
    (let (posted answers)
      (setq answers '("All checks" "Tomorrow"))
      (cl-letf (((symbol-function 'completing-read)
                 (lambda (_prompt _collection &rest _)
                   (prog1 (car answers) (setq answers (cdr answers)))))
                ((symbol-function 'triage-api-request)
                 (lambda (_method path &rest args)
                   (setq posted (list path (plist-get args :body))))))
        (triage-inbox-remind))
      (should (equal posted '("/v1/cards/r1/remind" ((check . :null) (minutes . 1440)))))
      (should (triage-queue-find "r1")))))

(ert-deftest triage-history-test-older-appends-and-clears-cursor ()
  "Plus loads the next history page and the header follows the cursor."
  (with-temp-buffer
    (triage-history-mode)
    (let ((row (lambda (id) `((card . ((id . ,id) (kind . "ask") (title . "T")))
                              (swipe . ((action . "answer") (at_ms . 2000)))))))
      (triage-history--show-body (current-buffer)
                                 `((cards . ,(list (funcall row "h1")))
                                   (today_count . 2) (next_before . 42)))
      (should (string-match-p "\\+ older" (triage-history--header-line)))
      (cl-letf (((symbol-function 'triage-history-fetch)
                 (lambda (then _else &optional before)
                   (should (eql before 42))
                   (funcall then `((cards . ,(list (funcall row "h2")))
                                    (today_count . 2) (next_before . nil))))))
        (triage-history-older))
      (should (= (length tabulated-list-entries) 2))
      (should-not triage-history--next-before)
      (should-not (string-match-p "\\+ older" (triage-history--header-line))))))

(provide 'triage-inbox-test)
;;; triage-inbox-test.el ends here
