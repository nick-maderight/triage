;;; triage-render-test.el --- ERT tests for the triage card layout -*- lexical-binding: t; -*-

;;; Commentary:

;; Tests for `triage-render.el'.  They draw a card into a buffer that no
;; window shows, which makes the text width `fill-column'.

;;; Code:

(require 'cl-lib)
(require 'ert)
(require 'triage-render)

(ert-deftest triage-render-test-lines-break-between-items ()
  "Headings, the facts line and the dock stay inside the text width."
  (with-temp-buffer
    (magit-section-mode)
    (setq fill-column 40)
    (let ((inhibit-read-only t))
      (triage-render-card
       '((id . "c1") (kind . "finding") (title . "Short title") (priority . 2)
         (source . ((uri . "tmux://work") (pane . "%1") (target . "work:1.0")
                    (cwd . "/srv/projects/long-name")))
         (star . ((situation . "The key is old.")))
         (options . (((label . "Go") (recommended . t)) ((label . "Stop")))))
       (triage-draft--make)
       (lambda (_id) #'ignore)))
    (let ((lines (split-string (buffer-string) "\n")))
      (dolist (line lines)
        (should (<= (string-width line) 40)))
      (dolist (item '("Kind finding" "Directory /srv/projects/long-name"
                      "C Acknowledge & close" "v Peek" "J Jump" "? more"))
        (should (cl-some (lambda (line) (string-search item line)) lines)))
      (dolist (heading '("Situation ─" "Action ─"))
        (should (cl-some (lambda (line) (string-prefix-p heading line)) lines))))))

(ert-deftest triage-render-test-side-margins ()
  "Margins take a fifth of each side until the text would drop under 60."
  (let ((triage-side-margin 0.2))
    (should (= (triage-render--margin 270) 54))
    (should (= (triage-render--margin 100) 20))
    (should (= (triage-render--margin 80) 10))
    (should (= (triage-render--margin 40) 2))))

(ert-deftest triage-render-test-markdown-heading-marks-hidden ()
  "A Markdown heading shows its title without the # marks."
  (skip-unless (require 'markdown-mode nil t))
  (let ((text (triage-render-markdown "## Summary\n\nAll hosts finished.")))
    (should (get-text-property 0 'invisible text))
    (should-not (get-text-property (string-search "Summary" text) 'invisible text))
    (should-not (get-text-property (string-search "All" text) 'invisible text))))

(defun triage-render-test--shown (&optional string)
  "Return the visible text of STRING, or of the current buffer."
  (with-current-buffer (if string (generate-new-buffer " *shown*" t) (current-buffer))
    (when string (insert string))
    (let ((pos (point-min)) (shown ""))
      (while (< pos (point-max))
        (let ((next (next-single-property-change pos 'invisible nil (point-max))))
          (unless (get-text-property pos 'invisible)
            (setq shown (concat shown (buffer-substring-no-properties pos next))))
          (setq pos next)))
      (when string (kill-buffer))
      shown)))

(defun triage-render-test--draw (card)
  "Return the visible lines of CARD drawn 60 columns wide."
  (with-temp-buffer
    (magit-section-mode)
    (setq fill-column 60)
    (let ((inhibit-read-only t))
      (triage-render-card card (triage-draft--make) (lambda (_id) #'ignore)))
    (split-string (triage-render-test--shown) "\n")))

(ert-deftest triage-render-test-markdown-markup-hidden ()
  "Links, bold, code and fences show their text without the Markdown marks."
  (skip-unless (require 'markdown-mode nil t))
  (let* ((text (triage-render-markdown
                "[PR #139](https://git.example/pulls/139) found **58 replies** in `a.log`, see [report](/tmp/r.md)."))
         (opened nil)
         (open (lambda (label)
                 (funcall (get-text-property (string-search label text) 'action text) nil)
                 opened)))
    (should (equal (triage-render-test--shown text) "PR #139 found 58 replies in a.log, see report."))
    (should (equal (get-text-property 1 'help-echo text) "https://git.example/pulls/139"))
    (cl-letf (((symbol-function 'browse-url) (lambda (url &rest _) (setq opened url))))
      (should (equal (funcall open "PR #139") "https://git.example/pulls/139"))
      (should (equal (funcall open "report") "file:///tmp/r.md")))
    ;; RET keeps the card's lead action on a link, as it does on a bare URL.
    (should (eq (get-text-property 1 'keymap text) triage-render-link-map))
    (should-not (keymap-lookup triage-render-link-map "RET")))
  ;; A lone * stays, because a glob or a product is as common as italic text.
  (dolist (literal '("Changed tests/*.test.js and ui/*.js only." "It is 2*3*4 wide." "Ran `ls **/*.rs`."))
    (should (equal (triage-render-test--shown (triage-render-markdown literal))
                   (string-replace "`" "" literal))))
  (with-temp-buffer
    (triage-render--insert-markdown "Run:\n\n```sh\nmake check\n```")
    (should (equal (triage-render-test--shown) "  Run:\n\n  make check\n"))))

(ert-deftest triage-render-test-info-reply-has-no-star-labels ()
  "An info card's reply follows a plain rule, and a bare note has no Action rule."
  (let* ((draw (lambda (star)
                 (triage-render-test--draw
                  `((id . "i1") (kind . "info") (status . "reply") (priority . 3)
                    (title . "The alert was correct.") (refs . ["/tmp/t.jsonl"])
                    (source . ((uri . "tmux://pane/%1") (pane . "%1") (cwd . "/srv/p")))
                    (star . ,star)
                    (body . "The alert was correct. The backup ran late.")
                    (options . (((label . "Acknowledge"))))))))
         (lines (funcall draw '((situation . "") (task . "") (action . "") (result . ""))))
         (rule (make-string 58 ?─)))
    (should-not (cl-some (lambda (line) (string-match-p "\\`\\(Result\\|Action\\) ─" line)) lines))
    (should (equal (cadr (member rule lines)) "  The alert was correct. The backup ran late."))
    (should (member "  n Note: (none)" lines))
    ;; A launch trail and a recommended action keep their own rules.
    (let ((lines (funcall draw '((situation . "Backups alarmed.") (action . "Raise the allowance.")))))
      (dolist (heading '("Situation ─" "Action ─"))
        (should (cl-some (lambda (line) (string-prefix-p heading line)) lines)))
      (should-not (cl-some (lambda (line) (string-prefix-p "Result ─" line)) lines)))))

(ert-deftest triage-render-test-card-lists-its-files ()
  "A card lists each file it hands over by name, and one without files has no list."
  (let* ((card '((id . "f1") (kind . "finding") (title . "Batch") (priority . 1)
                 (source . ((uri . "urn:test") (cwd . "/srv/p")))))
         (files '(files . ("/srv/p/leads.csv" "/srv/p/draft.eml")))
         (lines (triage-render-test--draw (cons files card)))
         (at (lambda (text) (cl-position-if (lambda (line) (string-search text line)) lines))))
    (should (funcall at "Files ─"))
    (should (< (funcall at "Files ─") (funcall at "leads.csv") (funcall at "draft.eml")))
    (should-not (cl-some (lambda (line) (string-prefix-p "Files ─" line))
                         (triage-render-test--draw card)))))

(ert-deftest triage-render-test-facts-name-the-engine ()
  "The facts name the harness of a session card, and none for a producer card."
  (let ((engine (lambda (card)
                  (let ((text (string-join
                               (triage-render-test--draw
                                `((id . "e1") (kind . "info") (priority . 3)
                                  (title . "Deploy check") ,@card))
                               "\n")))
                    (and (string-match "Engine \\([a-z]+\\)" text)
                         (match-string 1 text))))))
    (should (equal (funcall engine '((engine . "ompsdk")
                                     (source . ((uri . "ompsdk://session/s1") (cwd . "/srv/p")))))
                   "ompsdk"))
    (should (equal (funcall engine '((engine . "dsh")
                                     (source . ((uri . "dsh://session/s1") (cwd . "/srv/p")))))
                   "dsh"))
    ;; A pane card stores no engine and runs on omp.
    (should (equal (funcall engine '((source . ((uri . "tmux://pane/%1") (pane . "%1")
                                                (target . "work:1.0") (cwd . "/srv/p")))))
                   "omp"))
    ;; A producer's card ran no session.
    (should-not (funcall engine '((source . ((uri . "autorules://backup") (cwd . "/srv/p"))))))))

(ert-deftest triage-render-test-info-body-drops-repeated-title ()
  "An info body that opens with the card title as a heading starts below it."
  (should (equal (triage-render--untitled "# Backup report\n\n## Summary\n" "Backup report")
                 "## Summary\n"))
  (should (equal (triage-render--untitled "# Other\nText" "Backup report")
                 "# Other\nText")))

(ert-deftest triage-render-test-markdown-reuses-fontification ()
  "Equal Markdown text is fontified once and different text stays distinct."
  (skip-unless (require 'markdown-mode nil t))
  (when (boundp 'triage-render--markdown-cache)
    (clrhash (symbol-value 'triage-render--markdown-cache)))
  (let ((calls 0)
        (original (symbol-function 'triage-render--gfm)))
    (cl-letf (((symbol-function 'triage-render--gfm)
               (lambda (text)
                 (setq calls (1+ calls))
                 (funcall original text))))
      (let ((first (triage-render-markdown "## Summary\n\nAll hosts finished."))
            (second (triage-render-markdown "## Summary\n\nAll hosts finished.")))
        (should (equal-including-properties first second))
        (should (= calls 1)))
      (triage-render-markdown "## Different\n\nText.")
      (should (= calls 2)))))


(ert-deftest triage-render-test-markdown-fallback-is-not-cached ()
  "An identity Markdown fallback does not leave its source in the cache."
  (let ((triage-render--markdown-cache
         (make-hash-table :test #'equal :weakness 'value))
        (text (copy-sequence "plain fallback report body"))
        (original-require (symbol-function 'require)))
    (cl-letf (((symbol-function 'require)
               (lambda (feature &optional filename noerror)
                 (if (eq feature 'markdown-mode)
                     nil
                   (funcall original-require feature filename noerror)))))
      (should (eq (triage-render-markdown text) text))
      (should-not (gethash text triage-render--markdown-cache)))))

(ert-deftest triage-render-test-saved-edit-shows-under-its-option ()
  "A card whose option carries a draft offers E, and a saved edit shows under it."
  (let ((card '((id . "lf-1.v1") (kind . "finding") (record_only . t) (title . "Pat")
                (options . (((label . "Send") (recommended . t) (draft . "Hi Pat."))
                            ((label . "Skip"))))))
        (draft (triage-draft--make)))
    (with-temp-buffer
      (magit-section-mode)
      (let ((inhibit-read-only t))
        (triage-render-card card draft (lambda (_id) #'ignore)))
      (should (string-search "E Edit draft" (buffer-string)))
      (should-not (string-search "Your edit" (buffer-string))))
    (setf (triage-draft-edit draft) "Hello Pat,\n\nEdited by Nick.")
    (with-temp-buffer
      (magit-section-mode)
      (let ((inhibit-read-only t))
        (triage-render-card card draft (lambda (_id) #'ignore)))
      (let ((text (buffer-string)))
        (should (< (string-search "1 Send" text)
                   (string-search "Your edit" text)
                   (string-search "Edited by Nick." text)
                   (string-search "2 Skip" text)))))))

(ert-deftest triage-render-test-size-hook-skips-a-window-that-left ()
  "A window that changed buffer keeps the margins of its next buffer.
Emacs 31 also runs the buffer-local size hook when a window changes
buffer, so the hook must not act on the buffer now in the window."
  (let ((view (generate-new-buffer " *triage-render-view*"))
        (victim (generate-new-buffer " *triage-render-victim*"))
        (window (selected-window))
        (previous (window-buffer (selected-window))))
    (unwind-protect
        (progn
          (set-window-buffer window victim)
          (let ((triage-side-margin 0.2))
            (with-current-buffer view
              (triage-render--fit-window window)))
          (should (equal (window-margins window) '(nil))))
      (set-window-buffer window previous)
      (dolist (buffer (list view victim))
        (with-current-buffer buffer (set-buffer-modified-p nil))
        (kill-buffer buffer)))))
(ert-deftest triage-render-test-list-panel-shows-rows-and-acknowledge-all ()
  "A priority 5 list shows its rows, the current mark and G."
  (let* ((first '((id . "a") (kind . "info") (priority . 5) (title . "First read")
                  (source . ((uri . "upwork://reading") (label . "Upwork")))))
         (second '((id . "b") (kind . "info") (priority . 5) (title . "Second read")
                   (source . ((uri . "upwork://reading") (label . "Upwork")))))
         (triage-queue-cards (list first second)))
    (with-temp-buffer
      (magit-section-mode)
      (setq fill-column 60)
      (let ((inhibit-read-only t))
        (triage-render-card first (triage-draft--make) (lambda (_id) #'ignore)))
      (let ((text (buffer-string))
            (pos (cl-search "Second read" (buffer-string))))
        (should (string-match-p "2 in this list · Upwork" text))
        (should (string-match-p "Acknowledge all 2" text))
        (should pos)
        (should (equal (get-text-property pos 'triage-list-id) "b"))
        (should (equal (get-text-property (cl-search "First read" text) 'triage-list-id) "a"))))))

(ert-deftest triage-render-test-choice-card-shows-options-without-ack-or-later ()
  "A choice card shows its plain options and no ack or later dock button."
  (let ((text (with-temp-buffer
                (magit-section-mode)
                (setq fill-column 60)
                (let ((inhibit-read-only t))
                  (triage-render-card
                   '((id . "perm") (kind . "info") (priority . 2) (title . "Allow run?")
                     (options . (((label . "Allow once")) ((label . "Reject")))))
                   (triage-draft--make) (lambda (_id) #'ignore)))
                (buffer-string))))
    (should (string-match-p "Allow once" text))
    (should (string-match-p "Reject" text))
    (should-not (string-match-p "a Acknowledge" text))
    (should-not (string-match-p "l Later" text))))
(provide 'triage-render-test)
;;; triage-render-test.el ends here
