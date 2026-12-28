;;; triage-card.el --- Pure card model for the triage client -*- lexical-binding: t; -*-

;;; Commentary:

;; Pure functions over decoded card alists.  Each one ports a function
;; from ui/app.js, so the Emacs client shows the same status, title,
;; lead and options as the web inbox.  Nothing here does I/O.

;;; Code:

(require 'cl-lib)
(require 'seq)
(require 'subr-x)

(defconst triage-card-status-labels
  '(("complete" . ("Complete" . positive))
    ("complete-pending-verification" . ("Complete, pending verification" . positive))
    ("step-open" . ("Step left open" . warning))
    ("incomplete" . ("Incomplete" . negative))
    ("no-final-report" . ("No final report" . warning))
    ("no-status" . ("No final report" . warning))
    ("reply" . ("Reply"))
    ("plan-ready" . ("Plan ready"))
    ("waiting" . ("Waiting on you"))
    ("notice" . ("Notice")))
  "Map each card status to its (LABEL . TONE).
A status without a tone is stored as (LABEL), so its tone is nil.")

(defconst triage-card-report-prefixes
  '(("Done: " . "complete")
    ("Agent done: " . "step-open")
    ("Incomplete: " . "incomplete")
    ("Unreported: " . "no-final-report")
    ("Plan ready: " . "plan-ready"))
  "Title prefixes that state a report's outcome, mapped to that status.")

(defconst triage-card--ompsdk-uri-prefix "ompsdk://session/"
  "URI prefix of a card that belongs to an ompsdk session.")

(defconst triage-card--dsh-uri-prefix "dsh://session/"
  "URI prefix of a card that belongs to a dsh session.")

(defun triage-card--nonempty-p (value)
  "Return non-nil when VALUE is a non-empty string."
  (and (stringp value) (not (string-empty-p value))))

(defun triage-card--first-text (&rest values)
  "Return the first non-empty string among VALUES, or nil."
  (seq-find #'triage-card--nonempty-p values))

(defun triage-card--option-label (options index)
  "Return the label of the option at INDEX in OPTIONS, or nil."
  (and (integerp index) (alist-get 'label (nth index options))))

(defun triage-card--find-model (models selector)
  "Return the model in MODELS whose selector is SELECTOR, or nil."
  (and selector
       (cl-find selector models
                :key (lambda (model) (alist-get 'selector model))
                :test #'equal)))

(defun triage-card--pictographic-p (char)
  "Return non-nil when CHAR is a pictograph, joiner or variation selector."
  (or (memq (get-char-code-property char 'general-category) '(So Sk Cf))
      (memq char '(#xFE0F #x200D))))

(defun triage-card--strip-pictographs (text)
  "Return TEXT without its leading pictographs and the spaces after them."
  (let ((end 0))
    (while (and (< end (length text))
                (triage-card--pictographic-p (aref text end)))
      (setq end (1+ end)))
    (if (zerop end) text (string-trim-left (substring text end)))))

(defun triage-card--cwd-base (cwd)
  "Return the last path segment of CWD, ignoring trailing slashes."
  (car (last (split-string (replace-regexp-in-string "[\\/]+\\'" "" cwd)
                           "[\\/]"))))

(defun triage-card--legacy-status (card)
  "Return the status that CARD gets when it states none."
  (let ((kind (alist-get 'kind card)))
    (cond ((equal kind "info")
           (if (alist-get 'refs card) "no-final-report" "notice"))
          ((equal kind "plan") "plan-ready")
          ((member kind '("ask" "finding")) "waiting")
          (t "notice"))))

(defconst triage-card-modes
  '(("goal" "Goal" "The session works on it until it reports done." ?g)
    ("plan" "Plan" "Read-only planning. The plan arrives here for review before anything runs." ?P)
    ("plan-into" "Plan into" "Plans read-only, then runs the plan without review." ?p))
  "Launch sheet modes as (WIRE LABEL HELP KEY) rows, the ways a session starts.")

(defconst triage-card-tasks
  '(("investigate" "Investigate" "Read-only. The session checks the facts and reports back." "Investigating")
    ("fix" "Fix" "Finds the root cause, fixes it for good, and checks nothing else broke." "Fixing")
    ("act" "Act" "Carries out the work with the smallest change that fully solves it." "Acting"))
  "This constant lists launch tasks.  Each row contains all launch text.
The row stores the wire value, label, help, and verb, while the daemon
applies its direction text.")
(defun triage-card--acting-verb (mode task)
  "Return the past-tense verb shown for a dispatch in MODE and TASK."
  (if (member mode '("plan" "plan-into"))
      "Planning"
    (or (nth 3 (assoc task triage-card-tasks)) "Launching")))

(defun triage-card--answer-label (card answer index)
  "Return the text shown for ANSWER to question INDEX of CARD.
A multi-select answer joins its ticked labels and its text."
  (let ((options (alist-get 'options (nth index (alist-get 'questions card))))
        (text (alist-get 'text answer))
        (rows (assq 'options answer)))
    (if rows
        (or (triage-card--first-text
             (string-join
              (delq nil (append (mapcar (lambda (row)
                                          (triage-card--option-label options row))
                                        (cdr rows))
                                (list text)))
              ", "))
            "Nothing checked")
      (or (triage-card--first-text
           text (triage-card--option-label options (alist-get 'option answer)))
          "answer"))))

(defun triage-card--answer-labels (card answers)
  "Return the text shown for ANSWERS, one per question of CARD."
  (string-join (seq-map-indexed (lambda (answer index)
                                  (triage-card--answer-label card answer index))
                                answers)
               ", "))

(defun triage-card-heading (text)
  "Return the heading text of TEXT, or the empty string.
The heading is the first non-blank line, when it is a Markdown heading."
  (let ((line (cl-find-if-not #'string-empty-p
                              (mapcar #'string-trim
                                      (split-string (or text "") "\r?\n")))))
    (if (and line (string-match "^#\\{1,6\\}[ \t]+\\(.+\\)" line))
        (match-string 1 line)
      "")))

(defun triage-card-title-of (card)
  "Return the title of CARD.
An info card uses its body heading when one exists."
  (let ((title (or (alist-get 'title card) "")))
    (if (equal (alist-get 'kind card) "info")
        (let ((heading (triage-card-heading (alist-get 'body card))))
          (if (string-empty-p heading) title heading))
      title)))

(defun triage-card-status (card)
  "Return the status line of CARD as (:label LABEL :tone TONE :title TITLE).
Port of cardStatus and legacyStatus in ui/app.js."
  (let* ((title (or (alist-get 'title card) ""))
         (report (member (alist-get 'kind card) '("info" "plan")))
         (hit (and report
                   (seq-find (lambda (prefix) (string-prefix-p (car prefix) title))
                             triage-card-report-prefixes)))
         (hit-key (cdr hit))
         (legacy (triage-card--legacy-status card))
         (stated (or (alist-get 'status card) hit-key legacy))
         (key (if (assoc stated triage-card-status-labels) stated (or hit-key legacy)))
         (entry (cdr (assoc key triage-card-status-labels))))
    (list :label (car entry)
          :tone (cdr entry)
          :title (if hit
                     (let ((heading (triage-card-heading (alist-get 'body card))))
                       (if (string-empty-p heading)
                           (substring title (length (car hit)))
                         heading))
                   (triage-card-title-of card)))))

(defun triage-card--session-id (card engine prefix)
  "Return the id after PREFIX in the uri of CARD, when its engine is ENGINE."
  (let ((uri (alist-get 'uri (alist-get 'source card))))
    (when (and (equal (alist-get 'engine card) engine)
               (stringp uri)
               (string-prefix-p prefix uri))
      (let ((id (substring uri (length prefix))))
        (and (not (string-empty-p id)) id)))))

(defun triage-card-ompsdk-id (card)
  "Return the ompsdk session id of CARD, or nil when it has none."
  (triage-card--session-id card "ompsdk" triage-card--ompsdk-uri-prefix))

(defun triage-card-dsh-id (card)
  "Return the dsh session id of CARD, or nil when it has none."
  (triage-card--session-id card "dsh" triage-card--dsh-uri-prefix))

(defun triage-card-pane (card)
  "Return the pane that CARD came from, or nil.
An ompsdk card names its pane as ompsdk:ID and a dsh card as dsh:ID."
  (or (alist-get 'pane (alist-get 'source card))
      (let ((id (or (triage-card-ompsdk-id card) (triage-card-dsh-id card))))
        (and id (concat (if (triage-card-dsh-id card) "dsh:" "ompsdk:") id)))))

(defun triage-card-shown-pane (card)
  "Return the pane of CARD that Jump can show, or nil.
An ompsdk or dsh session runs inside the daemon, so it has no pane to jump to."
  (and (not (or (triage-card-ompsdk-id card) (triage-card-dsh-id card)))
       (triage-card-pane card)))

(defun triage-card-record-only-p (card)
  "Return non-nil when CARD is a record-only finding."
  (and (equal (alist-get 'kind card) "finding")
       (alist-get 'record_only card)))

(defun triage-card-choice-p (card)
  "Return non-nil when CARD is an info card that carries choices."
  (and (equal (alist-get 'kind card) "info")
       (>= (length (alist-get 'options card)) 2)))

(defun triage-card-list-key (card)
  "Return the list key of CARD, or nil when CARD belongs to no list."
  (let ((uri (alist-get 'uri (alist-get 'source card))))
    (cond ((and (equal (alist-get 'kind card) "info")
                (eql (alist-get 'priority card) 5)
                (triage-card--nonempty-p uri))
           uri)
          ((and (equal (alist-get 'kind card) "finding")
                (not (triage-card-record-only-p card))
                (triage-card--nonempty-p uri))
           (cons 'finding (cons uri (alist-get 'title card))))
          (t nil))))

(defun triage-card-list-row (card)
  "Return the first line shown for CARD in a list panel."
  (if (equal (alist-get 'kind card) "finding")
      (let* ((situation (alist-get 'situation (alist-get 'star card)))
             (line (car (split-string (or situation "") "\n"))))
        (if (triage-card--nonempty-p line) line (triage-card-title-of card)))
    (triage-card-title-of card)))

(defun triage-card-draft-index (card)
  "Return the index of the first option of CARD that carries a draft, or nil.
Only a record-only finding has one.  The Emacs client edits that draft in
a buffer.  The web inbox has no draft editor, so this has no app.js twin."
  (and (triage-card-record-only-p card)
       (cl-position-if (lambda (option)
                         (triage-card--nonempty-p (alist-get 'draft option)))
                       (alist-get 'options card))))

(defun triage-card-restorable-p (card)
  "Return non-nil when CARD is an info card for an exited run."
  (let ((id (or (alist-get 'id card) "")))
    (and (equal (alist-get 'kind card) "info")
         (or (string-prefix-p "exited:" id)
             (string-prefix-p "reload:exited:" id))
         t)))

(defun triage-card-recappable-p (card)
  "Return non-nil when CARD names a session with a transcript.
An omp card names the transcript in a ref.  A dsh card names its session in the
source address, which a history row keeps too."
  (or (string-prefix-p triage-card--dsh-uri-prefix
                       (or (alist-get 'uri (alist-get 'source card)) ""))
      (seq-some (lambda (ref)
                  (string-match-p "_[0-9a-f-]\\{36\\}\\.jsonl\\'" ref))
                (alist-get 'refs card))))

(defun triage-card-has-step-p (card)
  "Return non-nil when CARD is an info card with a next step to plan."
  (and (equal (alist-get 'kind card) "info")
       (triage-card--nonempty-p (alist-get 'action (alist-get 'star card)))
       t))

(defun triage-card-other-allowed-p (card step)
  "Return non-nil when the Other answer is offered on CARD at STEP.
Port of otherAllowed in ui/app.js."
  (let* ((kind (alist-get 'kind card))
         (questions (alist-get 'questions card))
         (question (and questions (nth step questions))))
    (cond ((and (triage-card-record-only-p card) (null questions)) t)
          ((and (equal kind "finding") (null questions)) nil)
          ((and questions (null question)) nil)
          ((and question
                (assq 'allow_other question)
                (null (alist-get 'allow_other question)))
           nil)
          (t (and (alist-get 'allow_other card)
                  (member kind '("ask" "plan" "finding"))
                  t)))))

(defun triage-card-rec-index (options)
  "Return the index of the first recommended option in OPTIONS, or 0."
  (or (cl-position-if (lambda (option) (alist-get 'recommended option)) options)
      0))

(defun triage-card-recommended-rows (options)
  "Return the indexes of the recommended options in OPTIONS.
A multi-select question opens with these rows ticked."
  (cl-loop for option in options
           for index from 0
           when (alist-get 'recommended option) collect index))

(defun triage-card-option-task (option)
  "Return the task selected by OPTION's label.
Port of optionTask in ui/app.js."
  (let* ((label-text (if (stringp option)
                         option
                       (or (alist-get 'label option) "")))
         (label (downcase (string-trim-left label-text)))
         (direction (if (stringp option) "" (or (alist-get 'direction option) ""))))
    (cond ((not (string-prefix-p "investigate" label)) "act")
          ;; Alert findings say Investigate, but their direction asks for the fix.
          ((or (string-search "fix" label)
               (string-match-p "ship the fix" (downcase direction)))
           "fix")
          (t "investigate"))))

(defun triage-card-sorted-options (options)
  "Return OPTIONS as (INDEX . OPTION) pairs, recommended ones first.
INDEX is the option's position in OPTIONS.  Callers show INDEX+1 as its
key, or a middle dot when INDEX is 9 or more.  Otherwise order is kept."
  (let* ((indexed (cl-loop for option in options
                           for index from 0
                           collect (cons index option)))
         (recommended (lambda (pair) (alist-get 'recommended (cdr pair)))))
    (append (cl-remove-if-not recommended indexed)
            (cl-remove-if recommended indexed))))

(defun triage-card-less-p (card-a card-b)
  "Return non-nil when CARD-A precedes CARD-B.
Sort by priority, creation time and id."
  (let ((priority-a (or (alist-get 'priority card-a) 5))
        (priority-b (or (alist-get 'priority card-b) 5))
        (created-a (or (alist-get 'created_ms card-a) 0))
        (created-b (or (alist-get 'created_ms card-b) 0)))
    (cond ((/= priority-a priority-b) (< priority-a priority-b))
          ((/= created-a created-b) (< created-a created-b))
          (t (string< (or (alist-get 'id card-a) "")
                      (or (alist-get 'id card-b) ""))))))

(defun triage-card-sort (cards)
  "Return a sorted copy of CARDS, ordered by `triage-card-less-p'."
  (sort (copy-sequence cards) #'triage-card-less-p))

(defun triage-card-counts (cards)
  "Return how many of CARDS are of each kind, as an alist.
Port of countsFrom in ui/app.js."
  (mapcar (lambda (kind)
            (cons (intern kind)
                  (cl-count kind cards
                            :key (lambda (card) (alist-get 'kind card))
                            :test #'equal)))
          '("ask" "plan" "finding" "info")))

(defun triage-card-source-name (source)
  "Return the short name of SOURCE, an alist with uri, label, cwd and target.
Port of sourceName in ui/app.js."
  (let* ((label (or (alist-get 'label source) ""))
         (target (alist-get 'target source))
         (window (if target
                     (replace-regexp-in-string "\\.[^.]*\\'" "" target)
                   ""))
         (rest (if (and (not (string-empty-p window))
                        (string-prefix-p (concat window " ") label))
                   (substring label (1+ (length window)))
                 label))
         (title (car (split-string (triage-card--strip-pictographs rest)
                                   "[[:space:]]*·[[:space:]]*")))
         (cwd (alist-get 'cwd source))
         (base (and cwd (triage-card--cwd-base cwd)))
         (uri (alist-get 'uri source)))
    (cond ((triage-card--nonempty-p title) title)
          ((triage-card--nonempty-p base) base)
          ((triage-card--nonempty-p uri) uri)
          (t "unknown"))))

(defun triage-card-directory (cwd)
  "Return CWD with a leading home directory shortened to ~."
  (replace-regexp-in-string "\\`/\\(?:home\\|Users\\)/[^/]+\\(/\\|\\'\\)"
                            "~\\1" cwd t))

(defun triage-card-age (ms now-ms)
  "Return how long ago MS was, relative to NOW-MS, as a short string.
The result is \"now\", or minutes, hours or days with an m, h or d suffix.
Port of age in ui/app.js."
  (let ((seconds (max 0 (/ (- now-ms ms) 1000.0))))
    (cond ((< seconds 60) "now")
          ((< seconds 3600) (format "%dm" (floor seconds 60)))
          ((< seconds 86400) (format "%dh" (floor seconds 3600)))
          (t (format "%dd" (floor seconds 86400))))))

(defun triage-card-clock (ms now)
  "Return the time of MS as %H:%M on NOW's day, else as %a %H:%M.
MS is milliseconds since the epoch.  NOW is a float time."
  (let* ((time (/ ms 1000.0))
         (today (string= (format-time-string "%F" time)
                         (format-time-string "%F" now))))
    (format-time-string (if today "%H:%M" "%a %H:%M") time)))

(defun triage-card--word-keys (word)
  "Return WORD's key candidates: downcase then upcase of each character."
  (mapcan (lambda (char) (list (downcase char) (upcase char)))
          word))

(defun triage-card-choice-keys (labels &optional fixed)
  "Return one single key per label in LABELS, mnemonic and unique.
FIXED, when non-nil, is a list parallel to LABELS.  A non-nil key there
is used as given, while a nil key falls back to the mnemonic choice.  A
free label takes the first free candidate its words offer in order, the
first word leading, the way Magit's dispatch menus key their commands.
Earlier labels keep their key, so every label gets its own.  Digits
finish the candidates when the letters run out."
  (let ((used ())
        (keys ())
        (rest fixed))
    (dolist (label labels (nreverse keys))
      (let* ((wanted (pop rest))
             (key (or wanted
                      (let ((candidates
                             (append
                              (mapcan #'triage-card--word-keys
                                      (split-string label "[^[:alnum:]]+" t))
                              (number-sequence ?1 ?9)))
                            (key nil))
                        (while (and candidates (null key))
                          (unless (memq (car candidates) used)
                            (setq key (car candidates)))
                          (setq candidates (cdr candidates)))
                        key))))
        (when (or (null key) (memq key used))
          (error "No key left for choice %s" label))
        (push key used)
        (push key keys)))))

(defun triage-card-effort-levels (catalog selector)
  "Return the thinking levels that the model SELECTOR accepts in CATALOG.
A model that lists its efforts, even as an empty list, gives that list.
Otherwise the catalog's thinking levels apply.  Port of effortLevels in
ui/app.js."
  (let* ((models (alist-get 'models catalog))
         (model (or (triage-card--find-model models selector)
                    (triage-card--find-model models (alist-get 'default catalog)))))
    (if (assq 'efforts model)
        (alist-get 'efforts model)
      (alist-get 'thinking catalog))))

(defun triage-card-swipe-status (swipe fallback)
  "Return the outcome text of SWIPE, or FALLBACK when it has none.
A done swipe reads done, or done with its reason in parentheses.
Port of the status in historyItem in ui/app.js."
  (let ((action (alist-get 'action swipe))
        (reason (alist-get 'reason swipe)))
    (cond ((equal action "done")
           (if (triage-card--nonempty-p reason)
               (format "done (%s)" reason)
             "done"))
          ((triage-card--nonempty-p action) action)
          (t fallback))))

(defun triage-card-swipe-details (card swipe)
  "Return the details of SWIPE on CARD, joined with \" · \".
The details are the chosen option label, the typed text when it differs
from that label, and the note.  An empty string means none."
  (let* ((label (triage-card--option-label (alist-get 'options card)
                                           (alist-get 'option swipe)))
         (text (alist-get 'text swipe))
         (draft (alist-get 'draft swipe))
         (note (alist-get 'note swipe)))
    (string-join
     (seq-filter #'triage-card--nonempty-p
                 (list label
                      (and (not (equal text label)) text)
                      (and (triage-card--nonempty-p draft)
                           (format "Edit: %s" draft))
                      (and (triage-card--nonempty-p note)
                           (format "Note: %s" note))))
     " · ")))

(defun triage-card-result-message (card verb body)
  "Return the status line for VERB on CARD with BODY.
Port resultMessage from ui/app.js."
  (let ((title (alist-get 'title card))
        (kind (alist-get 'kind card))
        (answers (alist-get 'answers body)))
    (cond
     ((equal verb "skip") (format "Skipped · %s" title))
     ((equal verb "later") (format "Later %d minutes · %s" (alist-get 'minutes body) title))
     ((equal verb "remind") (format "Reminder set · %s" title))
     ((and (equal verb "answer") (alist-get 'gate card)
           (triage-card--first-text (alist-get 'text body) (alist-get 'note body)))
      (format "Launching · %s" title))
     ((and (equal verb "answer") (triage-card-record-only-p card))
      (format "Recorded %s · %s"
              (or (triage-card--first-text
                   (alist-get 'text body)
                   (triage-card--option-label (alist-get 'options card)
                                              (alist-get 'option body)))
                  "answer")
              title))
    ((or (member verb '("dispatch" "dispatch-new"))
         (and (equal verb "answer") answers (equal kind "finding")))
      (format "%s · %s"
              (triage-card--acting-verb (alist-get 'mode body) (alist-get 'task body))
              title))
     ((equal verb "close") (format "Closed · %s" title))
     ((equal verb "report") (format "Requested report · %s" title))
     ((equal verb "restore") (format "Restoring run · %s" title))
     ((equal verb "cli") (format "Opened in CLI · %s" title))
     ((equal verb "next-prompt") (format "Sent next prompt · %s" title))
     ((and (equal verb "answer") (triage-card-choice-p card)
           (integerp (alist-get 'option body)))
      (format "Sent %s · %s"
              (or (triage-card--option-label (alist-get 'options card)
                                             (alist-get 'option body))
                  "answer")
              title))
     ((equal kind "info") (format "Acknowledged · %s" title))
     (answers
      (format "Sent %s · %s"
              (triage-card--answer-labels card answers)
              title))
     (t
      (format "%s %s · %s"
              (if (equal kind "finding") "Launched" "Sent")
              (or (triage-card--first-text
                   (alist-get 'text body)
                   (triage-card--option-label (alist-get 'options card)
                                              (alist-get 'option body)))
                  "Custom answer")
              title)))))

(declare-function triage-queue-draft "triage-queue" (card))
(declare-function triage-draft-answers "triage-queue" (draft))
(declare-function triage-draft-note "triage-queue" (draft))
(defun triage-card--quick-note (card)
  "Return CARD's trimmed note, or nil when it is blank."
  (let ((note (string-trim (triage-draft-note (triage-queue-draft card)))))
    (unless (string-empty-p note) note)))

(defun triage-card--quick-answers (card)
  "Return one answer per question of CARD, or nil where none is known.
A question with no stored answer takes its recommended option, and a
multi-select question takes every recommended one."
  (let ((stored (triage-draft-answers (triage-queue-draft card))))
    (seq-map-indexed
     (lambda (q i)
       (or (and stored (< i (length stored)) (aref stored i))
           (let ((rows (triage-card-recommended-rows (alist-get 'options q))))
             (cond ((null rows) nil)
                   ((alist-get 'multi q) (list (cons 'options (vconcat rows))))
                   (t (list (cons 'option (car rows))))))))
     (alist-get 'questions card))))

(defun triage-card-quick (card)
  "Return CARD's one-click suggestion as a plist, or nil.
The plist is (:label L :help H :verb V :body B), or (:label L :help H :pick I).
Port of quickOf in ui/app.js."
  (unless (or (triage-card-record-only-p card) (triage-card-choice-p card))
    (let* ((note (triage-card--quick-note card))
           (engine (cond ((triage-card-ompsdk-id card) "ompsdk")
                         ((triage-card-dsh-id card) "dsh")))
           (launch
            (lambda (task answer picks)
              (list :label (format "Plan into + %s" (capitalize task))
                    :help (concat picks
                                  (nth 2 (assoc "plan-into" triage-card-modes)) " "
                                  (nth 2 (assoc task triage-card-tasks)))
                    :verb (if answer "answer" "dispatch-new")
                    :body (append
                           (list (cons 'mode "plan-into")
                                 (cons 'task task)
                                 (cons 'note (or note :null))
                                 (cons 'engine engine))
                           answer)))))
      (cond
       ((equal (alist-get 'kind card) "info")
        (let* ((notice (equal (alist-get 'status card) "notice"))
               (broken (and notice (member (alist-get 'level card)
                                           '("warn" "warning" "error")))))
          (when (or (triage-card-has-step-p card) note broken)
            (funcall launch
                     (if (and notice (not (triage-card-has-step-p card))) "fix" "act")
                     nil ""))))
       ((alist-get 'questions card)
        (let ((answers (triage-card--quick-answers card)))
          (when (not (seq-contains-p answers nil))
            (let ((picks (format "Answers %s. " (triage-card--answer-labels card answers))))
              (if (equal (alist-get 'kind card) "finding")
                  (funcall launch "act" (list (cons 'answers answers)) picks)
                (list :label "Answer as recommended"
                      :help (string-trim picks)
                      :verb "answer"
                      :body (list (cons 'answers answers)
                                  (cons 'note (or note :null)))))))))
       (t
        (let* ((options (alist-get 'options card))
               (i (cl-position-if (lambda (o) (alist-get 'recommended o)) options))
               (option (and i (nth i options))))
          (when option
            (if (equal (alist-get 'kind card) "finding")
                (funcall launch (triage-card-option-task option)
                         (list (cons 'option i) (cons 'text :null))
                         (format "Answers %s. " (alist-get 'label option)))
              (list :label (alist-get 'label option)
                    :help (or (alist-get 'description option)
                              (if (equal (alist-get 'kind card) "plan")
                                  "Approves the plan, and the session runs it."
                                "Sends the recommended answer to the session."))
                    :pick i)))))))))

(defun triage-card-quick-action-p (card)
  "Return non-nil when CARD has a one-click quick action."
  (and (triage-card-quick card) t))

(defun triage-card-quick-action-label (card)
  "Return the label of CARD's quick action, or nil when none offered."
  (plist-get (triage-card-quick card) :label))

(defconst triage-card-actions
  (list
   (list 'quick :key "x"
         :label (lambda (card) (triage-card-quick-action-label card))
         :offered (lambda (card _step) (triage-card-quick-action-p card))
         :command 'triage-inbox-quick)
   (list 'plan :key "p"
         :label (lambda (card) (and (triage-card-has-step-p card) "Plan next step"))
         :command 'triage-inbox-plan)
   (list 'dispatch-new :key "d" :label "Dispatch new session"
         :command 'triage-inbox-dispatch-new)
   (list 'next-prompt :key "m" :label "Send next prompt"
         :offered (lambda (card _step) (triage-card-pane card))
         :command 'triage-inbox-next-prompt)
   (list 'fix :key "f" :command 'triage-inbox-fix)
   (list 'act :key "A" :command 'triage-inbox-act)
   (list 'plan-into :key "P" :command 'triage-inbox-plan-into)
   (list 'do-next :key "D" :label "Do next step"
         :offered (lambda (card _step) (triage-card-has-step-p card))
         :command 'triage-inbox-do-next)
   (list 'close :key "C" :label "Acknowledge & close"
         :help "Acknowledges the card and closes its session."
         :offered (lambda (card _step) (triage-card-pane card))
         :command 'triage-inbox-close)
   (list 'request :key "r" :label "Request final report"
         :offered (lambda (card _step)
                    (and (equal (alist-get 'kind card) "info")
                         (alist-get 'report_due card)
                         (triage-card-pane card)))
         :command 'triage-inbox-request-report)
   (list 'restore :key "R" :label "Restore run"
         :offered (lambda (card _step) (triage-card-restorable-p card))
         :command 'triage-inbox-restore)
   (list 'cli :key "O" :label "Open in CLI"
         :offered (lambda (card _step)
                    (or (triage-card-ompsdk-id card) (triage-card-dsh-id card)))
         :command 'triage-inbox-open-cli)
  (list 'ack :key "a" :label "Acknowledge"
        :help "Acknowledges the card and files it in History."
        :offered (lambda (card _step) (and (equal (alist-get 'kind card) "info")
                                           (not (triage-card-choice-p card))))
        :command 'triage-inbox-acknowledge)
  (list 'remind :key "M" :label "Remind me"
        :offered (lambda (card _step) (alist-get 'checks card))
        :command 'triage-inbox-remind)
  (list 'skip :key "s" :label "Skip" :command 'triage-inbox-skip)
  (list 'files :key "V"
        :offered (lambda (card _step) (alist-get 'files card))
        :command 'triage-inbox-view-file)
  (list 'context :key "t" :label "Context"
        :offered (lambda (card _step) (triage-card-recappable-p card))
        :command 'triage-inbox-context)
  (list 'later :key "l" :label "Later"
        :offered (lambda (card _step) (not (triage-card-choice-p card)))
        :command 'triage-inbox-later)
   (list 'peek :key "v" :label "Peek"
         :help "Shows the pane, where this prompt takes its answer."
         :offered (lambda (card _step) (triage-card-pane card))
         :command 'triage-inbox-peek)
   (list 'jump :key "J"
         :label "Jump"
         :offered (lambda (card _step) (triage-card-shown-pane card))
         :command 'triage-inbox-jump)
   (list 'note :key "n" :command 'triage-inbox-note)
   (list 'other :key "o" :offered #'triage-card-other-allowed-p
         :command 'triage-inbox-other)
   (list 'copy :key "w"
         :offered (lambda (card _step)
                    (and (equal (alist-get 'kind card) "info")
                         (triage-card--nonempty-p (alist-get 'body card))))
         :command 'triage-inbox-copy)
   (list 'executor :key "e"
         :offered (lambda (card _step) (equal (alist-get 'kind card) "plan"))
         :command 'triage-inbox-executor))
  "Every card action in dock order, one row per action.

Each row is (ID :key K :label L :offered P :command C).
L is a string, a function of the card, or absent.  An absent label means
the action has no dock button.  P is called as (P CARD STEP), and an
absent P means the action is always offered.")

(defun triage-card-offers-p (card id step)
  "Return non-nil when action ID is available on CARD at STEP."
  (let ((row (cdr (assq id triage-card-actions))))
    (and row
         (let ((offered (plist-get row :offered)))
           (or (null offered) (funcall offered card step)))
         t)))

(defun triage-card-label (card id step)
  "Return the button label of action ID on CARD at STEP, or nil.
The result is nil when the action is not offered or has no label."
  (when (triage-card-offers-p card id step)
    (let ((label (plist-get (cdr (assq id triage-card-actions)) :label)))
      (if (functionp label) (funcall label card) label))))

(defun triage-card-lead (card step)
  "Return the action that the dock of CARD leads with at STEP, or nil.
An info card leads with its first labeled action among plan, close and
ack.  A choice card leads with none, so Enter does nothing.  Every other
card leads with an option, so it has no lead."
  (when (and (equal (alist-get 'kind card) "info")
             (not (triage-card-choice-p card)))
    (cl-find-if (lambda (id) (triage-card-label card id step))
                '(plan close ack))))

(provide 'triage-card)
;;; triage-card.el ends here
