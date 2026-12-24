;;; triage-render.el --- Render triage cards, context items and Markdown -*- lexical-binding: t; -*-

;;; Commentary:

;; View code for the inbox and the context sheet.  Everything here inserts text
;; into the current buffer.  Card actions reach the inbox through the ACTIONS-FN
;; callback, so this file never requires the inbox.

;;; Code:

(require 'cl-lib)
(require 'goto-addr)
(require 'json)
(require 'magit-section)
(require 'subr-x)
(require 'triage-card)
(require 'triage-queue)

(defvar markdown-hide-urls)
(defvar markdown-hide-markup)
(defvar markdown-fontify-whole-heading-line)
(defvar markdown-fontify-code-blocks-natively)
(declare-function gfm-mode "markdown-mode")

(defface triage-status-positive '((t :inherit success))
  "Face for a positive card status label."
  :group 'triage)

(defface triage-status-warning '((t :inherit warning))
  "Face for a warning card status label."
  :group 'triage)

(defface triage-status-negative '((t :inherit error))
  "Face for a negative card status label."
  :group 'triage)

(defface triage-status-neutral '((t :inherit shadow))
  "Face for a neutral card status label."
  :group 'triage)

(defface triage-title '((t :weight bold :height 1.15))
  "Face for the title line of a card."
  :group 'triage)

(defface triage-muted '((t :inherit shadow))
  "Face for secondary text."
  :group 'triage)

(defface triage-key '((t :inherit help-key-binding))
  "Face for the key that triggers a button."
  :group 'triage)

(defface triage-primary '((t :inherit (bold link)))
  "Face for the primary button of a card."
  :group 'triage)

(defface triage-recommended '((t :inherit success))
  "Face for the Recommended tag on an option."
  :group 'triage)

(defface triage-rail '((t :inherit shadow))
  "Face for the priority rail characters of other cards."
  :group 'triage)

(defface triage-rail-current '((t :inherit (bold link)))
  "Face for the priority rail character of the shown card."
  :group 'triage)

(defun triage-render--face (text face)
  "Return TEXT with FACE applied through `font-lock-face'.
Return TEXT unchanged when FACE is nil."
  (if face (propertize text 'font-lock-face face) text))

(defun triage-render--present-p (string)
  "Return non-nil when STRING is a string with visible text."
  (and (stringp string) (not (string-blank-p string))))

(defun triage-render--digit (index)
  "Return the key for the option at INDEX: its digit, or \"·\" from ninth on."
  (if (< index 9) (number-to-string (1+ index)) "·"))

(defconst triage-render--indent "  "
  "Indent of the text under a section heading.")

(defun triage-render--gap ()
  "End the block before point with one blank line, unless it has one."
  (unless (or (< (- (point) (point-min)) 2)
              (equal (buffer-substring-no-properties (- (point) 2) (point)) "\n\n"))
    (insert "\n")))

(defcustom triage-side-margin 0.2
  "Fraction of the window width left blank on each side of the text."
  :type 'number
  :group 'triage)

(defconst triage-render--min-width 60
  "Narrowest text column that the side margins may leave.")

(defun triage-render--width ()
  "Return the text width of the current buffer's window.
Return `fill-column' when no window shows the buffer."
  (let ((window (get-buffer-window nil t)))
    (if window (window-body-width window) fill-column)))

(defun triage-render--margin (total)
  "Return the side margin for a window TOTAL columns wide.
The margin is `triage-side-margin' of TOTAL, narrowed so the text keeps
`triage-render--min-width' columns, and never under 2."
  (max 2 (min (round (* triage-side-margin total))
              (/ (- total triage-render--min-width) 2))))

(defun triage-render--fit-window (window)
  "Give WINDOW equal side margins from `triage-render--margin'.
Do nothing when WINDOW no longer shows this buffer: the size hook also
runs when a window changes buffer, and the window already shows the
next buffer."
  (when (eq (window-buffer window) (current-buffer))
    (let ((margin (triage-render--margin (window-total-width window))))
      (set-window-margins window margin margin))))

(defun triage-render--rule (&optional label)
  "Return LABEL and a muted rule that fills the rest of the text width.
Without LABEL the rule is the whole line.  The last two columns stay free
for the ellipsis of a collapsed section and the terminal's wrap column."
  (let* ((head (if label
                   (concat (triage-render--face label 'magit-section-heading) " ")
                 ""))
         (size (max 3 (- (triage-render--width) (string-width head) 2))))
    (concat head (triage-render--face (make-string size ?─) 'triage-muted))))

(defun triage-render-setup-view ()
  "Make the current buffer a centered reading view that wraps at words.
Wrapped lines keep their indent."
  (visual-line-mode 1)
  (visual-wrap-prefix-mode 1)
  ;; The size hook also runs when a window takes this buffer.  Emacs 31
  ;; runs `window-buffer-change-functions' for the buffer a window leaves
  ;; as well, while the window already shows the next buffer.
  (add-hook 'window-size-change-functions #'triage-render--fit-window nil t))

(defun triage-render--tone-face (tone)
  "Return the status face for TONE, neutral when TONE is nil."
  (pcase tone
    ('positive 'triage-status-positive)
    ('warning 'triage-status-warning)
    ('negative 'triage-status-negative)
    (_ 'triage-status-neutral)))

(defun triage-render--json-p (text)
  "Return non-nil when TEXT is valid JSON."
  (condition-case nil
      (let ((parsed (json-parse-string text))) (or parsed t))
    (error nil)))

(defvar-keymap triage-render-link-map
  :doc "Keys on the label of a Markdown link, the ones a bare URL has."
  "<mouse-2>" #'push-button
  "C-c RET" #'push-button)

(defun triage-render--gfm (text)
  "Return TEXT fontified by `gfm-mode', each face copied to `font-lock-face'.
The markup `gfm-mode' can hide is invisible, as are the # marks of each
heading.  A link shows its label, which opens it."
  (with-temp-buffer
    (insert text)
    (let ((markdown-hide-urls nil)
          (markdown-hide-markup nil)
          (markdown-fontify-whole-heading-line nil)
          (markdown-fontify-code-blocks-natively nil))
      (delay-mode-hooks (gfm-mode))
      (font-lock-ensure))
    (let ((result (buffer-substring-no-properties (point-min) (point-max)))
          (pos (point-min)))
      (while (< pos (point-max))
        (let* ((next (next-property-change pos nil (point-max)))
               (face (get-text-property pos 'face))
               (faces (ensure-list face))
               (url (get-text-property pos 'help-echo))
               (from (- pos (point-min)))
               (to (- next (point-min))))
          (when face
            (put-text-property from to 'font-lock-face face result))
          ;; A lone * or _ stays, because a glob or a product also reads as italics.
          (when (or (and (get-text-property pos 'invisible)
                         (not (member (buffer-substring pos next) '("*" "_"))))
                    (memq 'markdown-header-delimiter-face faces))
            (put-text-property from to 'invisible t result))
          ;; `gfm-mode' keeps a link's address in the label's help text, under any link title.
          (when (and (stringp url) (memq 'markdown-link-face faces))
            (let ((url (car (last (split-string url "\n")))))
              (add-text-properties
               from to
               (list 'button '(t) 'category 'default-button
                     'keymap triage-render-link-map 'follow-link t 'help-echo url
                     'action (lambda (_button)
                               ;; A bare path opens as a file, in Emacs unless it is a web page.
                               (browse-url (if (string-match-p "\\`[/~]" url)
                                               (concat "file://" (expand-file-name url))
                                             url))))
               result)))
          (setq pos next)))
      result)))

(defvar triage-render--markdown-cache
  (make-hash-table :test #'equal :weakness 'value)
  "Propertized Markdown keyed by source text.  Unused entries can be reclaimed.")

(defun triage-render-markdown (text)
  "Return TEXT as a propertized string ready for display.
JSON becomes one pretty-printed block.  Other text is fontified by `gfm-mode'
when markdown-mode is installed.  Otherwise TEXT is returned unchanged.
Equal source text reuses the earlier result."
  (or (gethash text triage-render--markdown-cache)
      (let* ((trimmed (string-trim text))
             (rendered
              (cond
               ((and (string-match-p "\\`[[{]" trimmed) (triage-render--json-p trimmed))
                (with-temp-buffer
                  (insert trimmed)
                  (json-pretty-print-buffer)
                  (buffer-string)))
               ((require 'markdown-mode nil t) (triage-render--gfm text))
               (t text))))
        (if (eq rendered text)
            rendered
          (puthash text rendered triage-render--markdown-cache)))))

(defun triage-render--insert-markdown (text &optional indent)
  "Insert TEXT as Markdown indented by INDENT, and make its links clickable.
INDENT defaults to `triage-render--indent'.  The text ends the line.  A line
of hidden markup only, such as a code fence, takes no room."
  (let ((start (point))
        (end (progn (insert (string-trim-right (triage-render-markdown text)) "\n")
                    (point-marker))))
    (save-excursion
      (goto-char start)
      (while (< (point) end)
        (cond ((eolp))
              ((text-property-any (point) (line-end-position) 'invisible nil)
               (insert (or indent triage-render--indent)))
              (t (put-text-property (point) (1+ (line-end-position)) 'invisible t)))
        (forward-line 1)))
    (goto-address-fontify start end)
    (set-marker end nil)))

(defun triage-render-button (label key face action)
  "Insert LABEL as a button preceded by KEY.
The button calls ACTION.  KEY uses `triage-key'; FACE styles the button.
ACTION takes no arguments."
  (insert (triage-render--face key 'triage-key) " ")
  (apply #'insert-text-button label
         'action (lambda (_button) (funcall action))
         'follow-link t
         (and face (list 'face face))))

(defun triage-render--question-text (question)
  "Return the text that names QUESTION, as the web inbox's stepTitle does."
  (if (alist-get 'star question)
      (alist-get 'label question)
    (alist-get 'question question)))

(defun triage-render--title (card step question status)
  "Return the title line for CARD.
STEP is the draft step, QUESTION is the current question and STATUS is the
`triage-card-status' plist."
  (let ((count (length (alist-get 'questions card))))
    (cond
     ((zerop count) (plist-get status :title))
     ((>= step count) "Review answers")
     (t (triage-render--question-text question)))))

(defun triage-render--facts (card)
  "Insert the muted facts line for CARD."
  (let* ((source (alist-get 'source card))
         (cwd (alist-get 'cwd source))
         (target (alist-get 'target source))
         ;; A pane card stores no engine, because omp is the harness in a pane.
         ;; A producer's card ran no session.
         (engine (or (alist-get 'engine card)
                     (and (alist-get 'pane source) "omp")))
         (created (alist-get 'created_ms card))
         (kind (concat (alist-get 'kind card)
                       (if (equal (alist-get 'level card) "error") " error" "")))
         (facts
          (delq nil
                (list (cons "From" (triage-card-source-name source))
                      (and (triage-render--present-p cwd)
                           (cons "Directory" (triage-card-directory cwd)))
                      (and target (cons "Pane" target))
                      (and engine (cons "Engine" engine))
                      (cons "Kind" kind)
                      (cons nil (let ((priority (alist-get 'priority card)))
                                  (if (eql priority 5) "Reading list" (format "P%s" priority))))
                      (and created
                           (cons "Created" (triage-card-clock created (float-time))))))))
    (dolist (fact facts)
      (let ((text (if (car fact)
                      (concat (triage-render--face (car fact) 'triage-muted)
                              " " (cdr fact))
                    (cdr fact))))
        (unless (bolp)
          (triage-render--separate (string-width text)
                                   (triage-render--face " · " 'triage-muted)))
        (insert text)))
    (insert "\n")
    (triage-render--gap)))

(defun triage-render--star (key heading text)
  "Insert a section named KEY with HEADING whose Markdown body is TEXT."
  (magit-insert-section (triage-star key)
    (magit-insert-heading (triage-render--rule heading))
    (triage-render--insert-markdown text)
    (triage-render--gap)))

(defun triage-render--stars (card star)
  "Insert the situation, plan, task and result sections of CARD, then its reply.
STAR is the star in effect: the current question's, else the card's.  The
body of an info card is its reply, which follows a rule with no label."
  (let* ((kind (alist-get 'kind card))
         (situation (alist-get 'situation star))
         (task (alist-get 'task star))
         (result (alist-get 'result star))
         (body (alist-get 'body card)))
    (when (triage-render--present-p situation)
      (triage-render--star 'situation "Situation" situation))
    (when (and (equal kind "plan") (triage-render--present-p body))
      (triage-render--star 'plan "Plan" body))
    (when (and (triage-render--present-p task)
               (not (equal task (triage-card-title-of card))))
      (triage-render--star 'task "Task" task))
    (when (triage-render--present-p result)
      (triage-render--star 'result "Result" result))
    (when (and (equal kind "info") (triage-render--present-p body))
      (triage-render--star 'reply nil
                           (triage-render--untitled body (triage-card-title-of card))))))

(defun triage-render--untitled (body title)
  "Return BODY without a leading \"# TITLE\" line, which repeats the card title."
  (if (and (triage-render--present-p title)
           (string-match (concat "\\`[ \t\n]*# +" (regexp-quote title) "[ \t]*\\(?:\n\\|\\'\\)")
                         body))
      (string-trim-left (substring body (match-end 0)))
    body))

(defun triage-render--answer (draft k)
  "Return the stored answer slot for question K of DRAFT, or nil."
  (let ((answers (triage-draft-answers draft)))
    (and (vectorp answers) (< k (length answers)) (aref answers k))))

(defun triage-render--answer-label (card k slot)
  "Return the label for answer SLOT to question K of CARD, or \"Unanswered\"."
  (cond ((null slot) "Unanswered")
        ((and (alist-get 'text slot) (not (assq 'options slot)))
         (format "“%s”" (alist-get 'text slot)))
        (t (triage-card--answer-label card slot k))))

(defun triage-render--option-rows (card options step with-direction actions-fn &optional edit)
  "Insert OPTIONS as buttons, recommended options first.
CARD is the card, STEP the question step or 0, and WITH-DIRECTION adds each
option's direction line.  ACTIONS-FN is called with (pick . INDEX).  The row
that RET picks ends with a RET hint when the card has no lead.  The rows of
a multi-select question show a tick box instead.  EDIT is the saved edit
that the option carrying a draft sends, shown under it.  A blank line
separates the options when any of them has a line under it."
  (let* ((rec (triage-card-rec-index options))
         (multi (alist-get 'multi (nth step (alist-get 'questions card))))
         (checked (and multi (triage-queue-checked card step)))
         (hint (not (or multi (triage-card-lead card step))))
         (lines (lambda (option)
                  (delq nil (list (alist-get 'description option)
                                  (and with-direction (alist-get 'direction option))))))
         (spaced (cl-some lines options)))
    (dolist (entry (triage-card-sorted-options options))
      (let* ((index (car entry))
             (option (cdr entry))
             (key (triage-render--digit index))
             (under (concat triage-render--indent (make-string (1+ (length key)) ?\s))))
        (insert triage-render--indent)
        (triage-render-button (concat (and multi (if (memq index checked) "[x] " "[ ] "))
                                      (alist-get 'label option))
                              key nil
                              (funcall actions-fn (cons 'pick index)))
        (when (and (alist-get 'recommended option) (not multi))
          (insert "  " (triage-render--face "Recommended" 'triage-recommended)))
        (when (and hint (= index rec))
          (insert "  " (triage-render--face "RET" 'triage-key)))
        (insert "\n")
        (dolist (line (funcall lines option))
          (insert (triage-render--face (concat under line) 'triage-muted) "\n"))
        (when (and edit (alist-get 'draft option))
          (insert under (triage-render--face "Your edit" 'triage-muted) "\n")
          (dolist (line (split-string edit "\n"))
            (insert under line "\n")))
        (when spaced (triage-render--gap))))))

(defun triage-render--other-row (count draft actions-fn)
  "Insert the Other button after COUNT options, then the draft text under it.
DRAFT supplies the text and ACTIONS-FN supplies the `other' action."
  (let ((key (if (< count 9) (number-to-string (1+ count)) "o")))
    (insert triage-render--indent)
    (triage-render-button "Other…" key nil (funcall actions-fn 'other))
    (insert "\n")
    (let ((text (triage-draft-other draft)))
      (when (triage-render--present-p text)
        (insert (triage-render--face
                 (concat triage-render--indent (make-string (1+ (length key)) ?\s) text)
                 'triage-muted)
                "\n")))))

(defun triage-render--plain-options (card draft actions-fn)
  "Insert option buttons for CARD without questions.
Add Other when allowed, and the draft editor when an option carries a
draft.  DRAFT and ACTIONS-FN follow the card renderer API."
  (let ((options (alist-get 'options card)))
    (triage-render--option-rows card options 0 t actions-fn (triage-draft-edit draft))
    (when (triage-card-other-allowed-p card 0)
      (triage-render--other-row (length options) draft actions-fn))
    (when (triage-card-draft-index card)
      (insert triage-render--indent)
      (triage-render-button "Edit draft" "E" nil (funcall actions-fn 'edit-draft))
      (insert "\n"))
    (triage-render--gap)))

(defun triage-render--question-step (card draft actions-fn)
  "Insert the options of the current question of CARD, then Other when allowed.
A multi-select question ends with its Next button.  DRAFT supplies the step
and ACTIONS-FN supplies the actions."
  (let* ((step (triage-draft-step draft))
         (questions (alist-get 'questions card))
         (question (nth step questions))
         (options (alist-get 'options question)))
    (insert triage-render--indent
            (triage-render--face (format "Question %d of %d" (1+ step) (length questions))
                                 'triage-muted)
            "\n")
    (triage-render--gap)
    (triage-render--option-rows card options step nil actions-fn)
    (when (triage-card-other-allowed-p card step)
      (triage-render--other-row (length options) draft actions-fn))
    (when (alist-get 'multi question)
      (triage-render--gap)
      (insert triage-render--indent)
      (triage-render-button "Next" "RET" 'triage-primary (funcall actions-fn 'next))
      (insert "\n"))
    (triage-render--gap)))

(defun triage-render--review (card draft actions-fn)
  "Insert the review step of CARD: one row per answer and the send button.
DRAFT supplies the answers and ACTIONS-FN supplies the actions."
  (let ((complete t))
    (cl-loop for question in (alist-get 'questions card)
             for k from 0
             do (let ((slot (triage-render--answer draft k)))
                  (unless slot (setq complete nil))
                  (insert triage-render--indent)
                  (triage-render-button
                   (triage-render--answer-label card k slot)
                   (triage-render--digit k) nil
                   (funcall actions-fn (cons 'step k)))
                  (insert (triage-render--face
                           (format "  %s (Change)" (triage-render--question-text question))
                           'triage-muted)
                          "\n")))
    (triage-render--gap)
    (insert triage-render--indent)
    (triage-render-button (if (equal (alist-get 'kind card) "finding")
                              "Dispatch answers"
                            "Send answers")
                          "RET"
                          (if complete 'triage-primary 'triage-muted)
                          (funcall actions-fn 'send-answers))
    (insert "\n")
    (triage-render--gap)))

(defun triage-render--execution (draft actions-fn)
  "Insert the execution model line of a live plan.
DRAFT supplies the chosen model and ACTIONS-FN supplies the actions."
  (let ((executor (triage-draft-executor draft)))
    (insert triage-render--indent)
    (triage-render-button
     (format "Execution model: %s"
             (if (triage-render--present-p executor)
                 executor
               "Default"))
     "e" nil (funcall actions-fn 'executor))
    (insert "\n")
    (triage-render--gap)))

(defun triage-render--note (draft actions-fn)
  "Insert the note line for DRAFT, a button that edits the note via ACTIONS-FN."
  (let ((note (triage-draft-note draft)))
    (insert triage-render--indent)
    (triage-render-button
     (format "Note: %s"
             (if (triage-render--present-p note)
                 (string-replace "\n" " ⏎ " note)
               "(none)"))
     "n" nil (funcall actions-fn 'note))
    (insert "\n")
    (triage-render--gap)))

(defun triage-render--action (card draft actions-fn star)
  "Insert the Action section of CARD: its action, options and note.
DRAFT supplies its text, ACTIONS-FN supplies actions and STAR is active.
An info card with no action holds only its note, under no heading."
  (let* ((kind (alist-get 'kind card))
         (questions (alist-get 'questions card))
         (action (alist-get 'action star)))
    (magit-insert-section (triage-star 'action)
      (when (or (not (equal kind "info")) (triage-render--present-p action))
        (magit-insert-heading (triage-render--rule "Action")))
      (when (triage-render--present-p action)
        (triage-render--insert-markdown action)
        (triage-render--gap))
      ;; The deck pins the card from here when the whole section is too tall.
      (let ((from (point)))
        (cond
         ((and (equal kind "info") (not (triage-card-choice-p card))))
         ((triage-card-choice-p card)
          (triage-render--plain-options card draft actions-fn))
         ((null questions)
          (triage-render--plain-options card draft actions-fn)
          (when (equal kind "plan")
            (triage-render--execution draft actions-fn)))
         ((< (triage-draft-step draft) (length questions))
          (triage-render--question-step card draft actions-fn))
         (t (triage-render--review card draft actions-fn)))
        (triage-render--note draft actions-fn)
        (put-text-property from (point) 'triage-choices t)))))
(defun triage-render--separate (columns separator)
  "Insert SEPARATOR before the next item of a line, COLUMNS wide.
Start a new line instead when the item would pass the text width."
  (insert (if (> (+ (current-column) (string-width separator) columns)
                 (triage-render--width))
              "\n"
            separator)))

(defun triage-render--dock (card step actions-fn)
  "Insert CARD's action dock at STEP.  ACTIONS-FN supplies button callbacks.
The quick action comes first, then the lead action with RET.  Other actions
follow in table order, wrapped between buttons to the width of the text."
  (let* ((buttons
          (delq nil
                (mapcar (lambda (entry)
                          (let ((label (triage-card-label card (car entry) step)))
                            (and label (cons (car entry) label))))
                        triage-card-actions)))
         (lead (triage-card-lead card step))
         (lead-button (assq lead buttons))
         (quick-button (assq 'quick buttons))
         (remaining (remq quick-button (remq lead-button buttons)))
         (ordered (append (when quick-button (list quick-button))
                          (when lead-button (list lead-button))
                          remaining)))
    (dolist (button ordered)
      (let* ((id (car button))
             (leadp (eq id lead))
             (key (concat (plist-get (cdr (assq id triage-card-actions)) :key)
                          (and leadp "/RET"))))
        (unless (bolp)
          (triage-render--separate (string-width (concat key " " (cdr button))) "   "))
        (triage-render-button (cdr button) key (and leadp 'triage-primary)
                              (funcall actions-fn id))
        (when (eq id 'quick)
          (insert "\n" (triage-render--face (triage-render--quick-help card (triage-render--width)) 'triage-muted) "\n"))))
    (unless (bolp)
      (triage-render--separate 6 "   "))
    (insert (triage-render--face "?" 'triage-key) " "
            (triage-render--face "more" 'triage-muted) "\n")))

(defun triage-render--quick-help (card width)
  "Return the explanation of CARD's quick action, filled to WIDTH columns."
  (let ((help (plist-get (triage-card-quick card) :help)))
    (if help
        (with-temp-buffer
          (insert help)
          (setq fill-column width)
          (fill-region (point-min) (point-max))
          (buffer-string))
      "")))

(defun triage-render--list-panel (card members actions-fn)
  "Insert the list panel for CARD with MEMBERS above it.
Each row opens its card through ACTIONS-FN, which receives (show . ID)."
  (when (>= (length members) 2)
    (let* ((source (alist-get 'source card))
           (label (or (alist-get 'label source)
                      (triage-card-source-name source)))
           (current (alist-get 'id card)))
      (insert (triage-render--face
               (format "%d in this list · %s" (length members) label)
               'triage-muted)
              "\n")
      (dolist (member members)
        (let* ((id (alist-get 'id member))
               (row (triage-card-list-row member))
               (prefix (if (equal id current) "▸ " "  "))
               (face (if (equal id current) 'triage-primary 'default))
               (start (point)))
          (insert prefix)
          (insert-text-button row
                             'action (lambda (_button)
                                       (funcall (funcall actions-fn (cons 'show id))))
                             'follow-link t
                             'face face)
          (put-text-property start (point) 'triage-list-id id)
          (when (equal id current)
            (put-text-property start (point) 'aria-current "true"))
          (insert "\n")))
      (when (eql (alist-get 'priority card) 5)
        (insert triage-render--indent)
        (triage-render-button (format "Acknowledge all %d" (length members))
                              "G" 'triage-primary
                              (funcall actions-fn 'acknowledge-list))
        (insert "\n"))
      (triage-render--gap))))

(defun triage-render-card (card draft actions-fn)
  "Insert CARD as one `triage-card' section, shaped by DRAFT.
ACTIONS-FN is called with an action id from `triage-card-actions', or with
\(pick . INDEX) for an option, (step . INDEX) for a review row, `next',
`send-answers' or `edit-draft'.  It returns a zero-argument function that
runs the action."
  (let* ((questions (alist-get 'questions card))
         (step (if questions (triage-draft-step draft) 0))
         (question (nth step questions))
         (star (or (alist-get 'star question) (alist-get 'star card)))
         (status (triage-card-status card))
         (members (and (triage-card-list-key card)
                       (boundp 'triage-queue-cards)
                       (cl-remove-if-not
                        (lambda (other)
                          (equal (triage-card-list-key other)
                                 (triage-card-list-key card)))
                        triage-queue-cards))))
    (when (and members (>= (length members) 2))
      (triage-render--list-panel card members actions-fn))
    (magit-insert-section (triage-card (alist-get 'id card))
      (insert (triage-render--face (plist-get status :label)
                                   (triage-render--tone-face (plist-get status :tone)))
              "\n")
      (insert (triage-render--face
               (or (triage-render--title card step question status) "")
               'triage-title)
              "\n")
      (triage-render--facts card)
      (triage-render--stars card star)
      (triage-render--action card draft actions-fn star)
      (insert (triage-render--rule) "\n")
      (triage-render--dock card step actions-fn))))

(defun triage-render-context-item (card swipes anchor-p in-session-p)
  "Insert CARD as one context item, given its SWIPES.
ANCHOR-P marks the card the context was opened from, which starts expanded.
IN-SESSION-P prefixes the heading with a bar.  A superseded card is muted."
  (let* ((id (alist-get 'id card))
         (swipe (car (last swipes)))
         (superseded (equal (alist-get 'reason swipe) "superseded"))
         (recorded (and (triage-card-record-only-p card)
                        (equal (alist-get 'action swipe) "done")
                        (equal (alist-get 'reason swipe) "recorded")))
         (created (alist-get 'created_ms card))
         (heading (format "%s%s · %s · %s · %s%s"
                          (if in-session-p "┃ " "")
                          (alist-get 'kind card)
                          (if recorded "Recorded"
                            (plist-get (triage-card-status card) :label))
                          (triage-card-source-name (alist-get 'source card))
                          (if created (triage-card-clock created (float-time)) "Time unknown")
                          (if anchor-p " · This card" "")))
         (title (alist-get 'title card))
         (details (and swipe (triage-card-swipe-details card swipe)))
         (result (if swipe
                     (concat (triage-card-swipe-status swipe "queued")
                             (and (triage-render--present-p details)
                                  (concat " · " details)))
                   "queued"))
         (body (alist-get 'body card)))
    (magit-insert-section (triage-context-item id (not anchor-p))
      (magit-insert-heading
        (triage-render--face heading (and superseded 'triage-muted)))
      (insert triage-render--indent
              (if (triage-render--present-p title) title "Untitled card") "\n"
              triage-render--indent (triage-render--face result 'triage-muted) "\n")
      (when (triage-render--present-p body)
        (triage-render--gap)
        (magit-insert-section (triage-context-report id (not anchor-p))
          (magit-insert-heading (concat triage-render--indent "Report"))
          (triage-render--insert-markdown
           (triage-render--untitled body title)
           (concat triage-render--indent triage-render--indent))))
      (triage-render--gap))))

(provide 'triage-render)
;;; triage-render.el ends here
