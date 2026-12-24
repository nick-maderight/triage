;;; triage-launch.el --- Dispatch and New session sheets for triage -*- lexical-binding: t; -*-

;;; Commentary:

;; The Dispatch and New session sheets.  Each is an edit buffer.  Its
;; read-only preamble lists the options, each beside the key that changes
;; it, the way a Magit menu does.  On those rows one key changes an
;; option, `q' cancels and TAB moves into the body below, which holds the
;; instruction or the prompt.  `C-c C-c' launches from either area.
;; `C-c C-k' cancels and S-TAB or `C-c C-o' returns to the options.  A context
;; Dispatch sends an Org heading, a mail thread or other Emacs context the way
;; a card is dispatched.  The functions here port openDispatch, submitDispatch,
;; openCompose and submitCompose from ui/app.js.

;;; Code:

(require 'cl-lib)
(require 'seq)
(require 'subr-x)
(require 'url-util)
(require 'triage-api)
(require 'triage-card)
(require 'triage-queue)
(require 'triage-render)

(defconst triage-launch--dispatch-buffer "*triage dispatch*"
  "Name of the Dispatch sheet buffer.  One sheet serves every card.")

(defconst triage-launch--compose-buffer "*triage new session*"
  "Name of the New session sheet buffer.")

(defconst triage-launch--context-buffer "*triage dispatch context*"
  "Name of the Dispatch sheet buffer that sends Emacs context.")

(defconst triage-launch--max-image-bytes 10485760
  "Largest image the daemon accepts, in decoded bytes.")

(defconst triage-launch--image-types
  '(("png" . "image/png") ("jpg" . "image/jpeg") ("jpeg" . "image/jpeg")
    ("webp" . "image/webp") ("gif" . "image/gif"))
  "Image file extensions mapped to the media types the daemon accepts.")

(defvar triage-launch--daemon-engine nil
  "Engine the daemon runs by default, learned from its model catalog.")

(defvar triage-launch--last-dispatch-engine nil
  "Engine last chosen in the Dispatch sheet, or nil for Default.")

(defvar triage-launch--last-compose-mode nil
  "Mode last chosen in the New session sheet, or nil for the default mode.")

(defvar triage-launch--last-compose-task "fix"
  "Task last chosen in the New session sheet.")

(defvar-local triage-launch--kind nil
  "Kind of this sheet, one of `dispatch', `context' or `compose'.")

(defvar-local triage-launch--card-id nil
  "Id of the card a Dispatch sheet launches.")

(defvar-local triage-launch--context nil
  "Emacs context that a context Dispatch sheet sends as its prompt.")

(defvar-local triage-launch--mode nil
  "Wire name of the mode the sheet shows.")

(defvar-local triage-launch--task nil
  "Wire name of the task the sheet shows.")

(defvar-local triage-launch--engine nil
  "Engine the sheet launches on, or nil for the daemon's engine.")

(defvar-local triage-launch--model nil
  "Model selector the sheet launches with, or nil for Default.")

(defvar-local triage-launch--thinking nil
  "Thinking level the sheet launches with, or nil for Default.")

(defvar-local triage-launch--executor nil
  "Execution model selector for plan-into, or nil for Default.")

(defvar-local triage-launch--executor-thinking nil
  "Executor thinking level for plan-into, or nil for Default.")

(defvar-local triage-launch--start-request-id nil
  "Request id reused while the launch body is unchanged.")

(defvar-local triage-launch--start-request-body nil
  "Body the stored request id was minted for.")
(defvar-local triage-launch--cwd nil
  "Working directory of a session launch, or nil for the home directory.")

(defvar-local triage-launch--session nil
  "Tmux session of a session launch, or nil for the default session.")

(defvar-local triage-launch--image nil
  "Image plist (:media_type :data :name) attached to the sheet, or nil.")

(defvar-local triage-launch--option nil
  "Index of the option a Dispatch sheet answers with, or nil.")

(defvar-local triage-launch--answers nil
  "Answers to a finding's questions that a Dispatch sheet sends, or nil.")

(defvar-local triage-launch--body-start nil
  "Marker at the start of the editable body, after the preamble.")

(defvar-local triage-launch--body-offset nil
  "Offset into the body where point was when it left for the options, or nil.")

(defvar-local triage-launch--catalogs nil
  "Alist from engine name to the model catalog loaded in this sheet.")

(defvar-local triage-launch--catalog-waiters nil
  "Alist from request key to callbacks waiting for that catalog.")

(defvar-local triage-launch--generation 0
  "Generation of this sheet, incremented when it opens another task.")

(defvar-local triage-launch--tmux-sessions nil
  "Tmux session names that a New session offers.")

(defvar-local triage-launch--tmux-default nil
  "Name of the default tmux session.")

(defvar-local triage-launch--directories nil
  "Working directories that a New session offers.")

(defun triage-launch--nonempty (value)
  "Return VALUE trimmed when it is a non-empty string, else nil."
  (let ((text (and (stringp value) (string-trim value))))
    (and text (not (string-empty-p text)) text)))

(defun triage-launch--or-null (value)
  "Return VALUE trimmed when non-empty, else `:null' for the JSON body."
  (or (triage-launch--nonempty value) :null))

(defun triage-launch--default-label (name)
  "Return the Default row label that names NAME, or plain Default when nil."
  (if name (format "Default (%s)" name) "Default"))

(defun triage-launch--valid (value rows)
  "Return VALUE when it is a string with a row in ROWS, else nil."
  (and (stringp value) (assoc value rows) value))

(defun triage-launch--mode-label ()
  "Return the label of the current mode."
  (nth 1 (assoc (triage-launch--effective-mode) triage-card-modes)))

(defun triage-launch--mode-help (mode)
  "Return the help line of MODE."
  (nth 2 (assoc mode triage-card-modes)))

(defun triage-launch--task-label ()
  "Return the label of the current task."
  (nth 1 (assoc triage-launch--task triage-card-tasks)))

(defun triage-launch--card-title ()
  "Return the title of the Dispatch sheet's card or context.
A card that left the queue shows its id.  A context shows its first line."
  (if (eq triage-launch--kind 'context)
      (car (split-string triage-launch--context "\n"))
    (let ((card (and triage-launch--card-id (triage-queue-find triage-launch--card-id))))
      (if card (triage-card-title-of card) (or triage-launch--card-id "")))))

(defun triage-launch--body ()
  "Return the body text of the sheet, without the preamble."
  (buffer-substring-no-properties triage-launch--body-start (point-max)))

(defun triage-launch--set-body (text)
  "Replace the body of the sheet with TEXT.
Point on the option rows stays there."
  (let ((inhibit-read-only t))
    (save-excursion
      (delete-region triage-launch--body-start (point-max))
      (goto-char triage-launch--body-start)
      (insert text)))
  (setq triage-launch--body-offset nil))

(defun triage-launch--cached-catalog (engine)
  "Return the cached catalog for ENGINE, or the daemon's when ENGINE is nil."
  (cdr (assoc (or engine triage-launch--daemon-engine) triage-launch--catalogs)))

(defun triage-launch--offered-modes ()
  "Return the mode rows available for the sheet's engine.
dsh runs Goal or Plan into."
  (let ((engine (triage-launch--effective-engine)))
    (cond ((equal engine "dsh")
           (seq-filter (lambda (row) (member (car row) '("goal" "plan-into")))
                       triage-card-modes))
          (t triage-card-modes))))

(defun triage-launch--effective-mode ()
  "Return the mode shown by the sheet.
An unpicked mode is the default mode of the sheet engine's catalog.  Before a
catalog loads it is Plan into."
  (or (triage-launch--valid triage-launch--mode (triage-launch--offered-modes))
      (let ((default (alist-get 'default_mode
                                (triage-launch--cached-catalog triage-launch--engine))))
        (triage-launch--valid default (triage-launch--offered-modes)))
      (triage-launch--valid "plan-into" (triage-launch--offered-modes))
      "goal"))

(defun triage-launch--with-catalog (engine fn)
  "Call FN with the model catalog for ENGINE, loading it asynchronously if needed."
  (if-let* ((cached (triage-launch--cached-catalog engine)))
      (funcall fn cached)
    (let* ((buffer (current-buffer))
           (generation triage-launch--generation)
           (key (cons generation (or engine "")))
           (pending (assoc key triage-launch--catalog-waiters)))
      (message "Loading models…")
      (if pending
          (setcdr pending (cons fn (cdr pending)))
        (push (cons key (list fn)) triage-launch--catalog-waiters)
        (triage-api-request
         'get (if engine
                  (format "/v1/models?engine=%s" (url-hexify-string engine))
                "/v1/models")
         :then
         (lambda (catalog)
           (when (buffer-live-p buffer)
             (with-current-buffer buffer
               (when (= generation triage-launch--generation)
                 (unless engine
                   (setq triage-launch--daemon-engine (alist-get 'engine catalog)))
                 (push (cons (or engine (alist-get 'engine catalog)) catalog)
                       triage-launch--catalogs)
                 (let ((callbacks (cdr (assoc key triage-launch--catalog-waiters))))
                   (setq triage-launch--catalog-waiters
                         (delq (assoc key triage-launch--catalog-waiters)
                               triage-launch--catalog-waiters))
                   (dolist (callback (reverse callbacks))
                     (funcall callback catalog)))))))
         :else
         (lambda (_status text)
           (when (buffer-live-p buffer)
             (with-current-buffer buffer
               (when (= generation triage-launch--generation)
                 (setq triage-launch--catalog-waiters
                       (delq (assoc key triage-launch--catalog-waiters)
                             triage-launch--catalog-waiters))
                 (message "%s"
                          (propertize (format "Could not load models: %s" text)
                                      'face 'error)))))))))))

(defun triage-launch--effective-engine ()
  "Return the engine this sheet launches on: its own choice, else the daemon's."
  (or triage-launch--engine triage-launch--daemon-engine))

(defun triage-launch--engine-name ()
  "Return the effective engine name, or `daemon' when the daemon is unreachable."
  (or (triage-launch--effective-engine) "daemon"))

(defun triage-launch--find-model (catalog selector)
  "Return the model in CATALOG whose selector is SELECTOR, or nil."
  (and selector
       (seq-find (lambda (model) (equal (alist-get 'selector model) selector))
                 (alist-get 'models catalog))))

(defun triage-launch--model-fallback (catalog selector)
  "Return the name of the model SELECTOR names in CATALOG.
Without such a row, return SELECTOR, or the engine's Default name when nil."
  (let ((model (triage-launch--find-model catalog selector)))
    (cond (model (alist-get 'name model))
          (selector selector)
          (t (format "%s default" (triage-launch--engine-name))))))

(defun triage-launch--default-pick (catalog)
  "Return the (SELECTOR . THINKING) that unset model and thinking run at.
CATALOG supplies them.  In Goal on dsh that is the goal_default row; every
other mode takes the default and default_thinking."
  (if (and (equal (triage-launch--effective-mode) "goal")
           (alist-get 'goal_default catalog))
      (cons (alist-get 'goal_default catalog)
            (alist-get 'goal_default_thinking catalog))
    (cons (alist-get 'default catalog) (alist-get 'default_thinking catalog))))

(defun triage-launch--model-default ()
  "Return the Default row label for the model."
  (let ((catalog (triage-launch--cached-catalog triage-launch--engine)))
    (triage-launch--default-label
     (triage-launch--model-fallback catalog
                                    (car (triage-launch--default-pick catalog))))))

(defun triage-launch--thinking-default ()
  "Return the Default row label for the thinking level.
On a row that lists its efforts, the default level names itself only when the
row lists it; otherwise dsh's own default applies.  A row without efforts takes
the catalog's default level."
  (let* ((catalog (triage-launch--cached-catalog triage-launch--engine))
         (pick (triage-launch--default-pick catalog))
         (row (triage-launch--find-model
               catalog (or triage-launch--model (car pick))))
         (level (cdr pick))
         (engine-default (format "%s default" (triage-launch--engine-name))))
    (triage-launch--default-label
     (cond ((not (assq 'efforts row)) (or level engine-default))
           ((member level (alist-get 'efforts row)) level)
           (t engine-default)))))

(defun triage-launch--executor-default ()
  "Return the Default row label for the execution model.
It names the daemon's execution model, or omp's smol role when it has none."
  (let* ((catalog (triage-launch--cached-catalog triage-launch--engine))
         (default (alist-get 'default_executor catalog))
         (model (triage-launch--find-model catalog default)))
    (triage-launch--default-label
     (cond (model (alist-get 'name model))
           (default default)
           (t "omp smol role")))))

(defun triage-launch--engine-text ()
  "Return the value shown in the Engine row."
  (or triage-launch--engine
      (triage-launch--default-label (triage-launch--effective-engine))))

(defun triage-launch--model-text ()
  "Return the value shown in the Model row."
  (or triage-launch--model (triage-launch--model-default)))

(defun triage-launch--thinking-text ()
  "Return the value shown in the Thinking row."
  (or triage-launch--thinking (triage-launch--thinking-default)))

(defun triage-launch--executor-text ()
  "Return the value shown in the Exec model row."
  (or triage-launch--executor (triage-launch--executor-default)))

(defconst triage-launch--advanced-keys '("d" "t" "x" "X")
  "Keys of the option rows that show only while Advanced is shown.")

(defvar triage-launch--advanced nil
  "Non-nil while launch sheets show their Advanced rows.
The Directory, Thinking, Exec model and Exec effort rows show, and their
keys act, only then.  It stays as it was from one sheet to the next.")

(defun triage-launch-toggle-advanced ()
  "Show or hide the Advanced rows of launch sheets."
  (interactive)
  (setq triage-launch--advanced (not triage-launch--advanced))
  (triage-launch--draw))

(defun triage-launch--executor-effort-default ()
  "Return the Default row label for the execution effort.
It names the level a Plan into launch runs at.  On a row that lists its
efforts, the level is default_executor_thinking, else the row's level, else
high.  It names itself only when the row lists it; otherwise dsh's own default
applies.  Other rows keep omp's rule: a selector that names a level keeps it,
a role takes the level omp's config gives it, and any other model runs at high."
  (let* ((catalog (triage-launch--cached-catalog triage-launch--engine))
         (executor (or triage-launch--executor
                       (alist-get 'default_executor catalog)
                       "@smol"))
         (row (triage-launch--find-model catalog executor))
         (named (and (string-search ":" executor)
                     (car (last (split-string executor ":"))))))
    (triage-launch--default-label
     (cond ((assq 'efforts row)
            (let ((level (or (alist-get 'default_executor_thinking catalog)
                             (alist-get 'level row)
                             "high")))
              (if (member level (alist-get 'efforts row))
                  level
                (format "%s default" (triage-launch--engine-name)))))
           ((member named (alist-get 'thinking catalog)) named)
           (t (or (alist-get 'level row) "high"))))))

(defun triage-launch--executor-effort-text ()
  "Return the value shown in the Exec effort row."
  (or triage-launch--executor-thinking (triage-launch--executor-effort-default)))

(defun triage-launch--directory-text ()
  "Return the value shown in the Directory row."
  (or triage-launch--cwd "Default (Home directory)"))

(defun triage-launch--session-text ()
  "Return the value shown in the tmux session row."
  (or triage-launch--session
      (triage-launch--default-label triage-launch--tmux-default)))

(defun triage-launch--image-text ()
  "Return the value shown in the Image row."
  (if triage-launch--image (plist-get triage-launch--image :name) "none"))

(defvar-keymap triage-launch-options-map
  :doc "Keys on the option rows of a launch sheet.
One key changes an option, the way a Magit menu does."
  :suppress t
  "m" #'triage-launch-set-mode
  "T" #'triage-launch-set-task
  "d" #'triage-launch-set-directory
  "s" #'triage-launch-set-session
  "e" #'triage-launch-set-engine
  "M" #'triage-launch-set-model
  "t" #'triage-launch-set-thinking
  "x" #'triage-launch-set-executor
  "X" #'triage-launch-set-executor-effort
  "a" #'triage-launch-attach-image
  "y" #'triage-launch-paste-image
  "D" #'triage-launch-drop-image
  "A" #'triage-launch-toggle-advanced
  "q" #'triage-launch-cancel
  "TAB" #'triage-launch-edit)

(defun triage-launch--keys (hints)
  "Return HINTS, a list of (KEY . WORD), as one line of key hints."
  (mapconcat (lambda (hint)
               (concat (propertize (car hint) 'face 'triage-key) " " (cdr hint)))
             hints "   "))

(defun triage-launch--offers-p (key)
  "Return non-nil when KEY names an option on this sheet.
The Advanced keys name an option only while Advanced is shown."
  (and (or triage-launch--advanced
           (not (member key triage-launch--advanced-keys)))
       (pcase key
         ((or "x" "X") (equal (triage-launch--effective-mode) "plan-into"))
         ("d" (memq triage-launch--kind '(compose context)))
         ("s" (and (memq triage-launch--kind '(compose context))
                   (not (member (triage-launch--effective-engine)
                                '("ompsdk" "dsh")))))
         (_ t))))

(defun triage-launch--require (key)
  "Signal `user-error' unless KEY names an option on this sheet."
  (cond ((and (member key triage-launch--advanced-keys)
              (not triage-launch--advanced))
         (user-error "Press A to show the Advanced options first"))
        ((not (triage-launch--offers-p key))
         (user-error "This sheet has no %s option" key))))

(defun triage-launch--row (key label value)
  "Return a preamble row of KEY, LABEL in a muted column and VALUE.
KEY is the key that changes the option.  A long VALUE wraps under its
own start.  Return nil when the sheet does not offer the option."
  (when (triage-launch--offers-p key)
    (propertize (concat (propertize (format "%-3s" key) 'face 'triage-key)
                        (propertize (format "%-14s" label) 'face 'triage-muted)
                        value)
                'wrap-prefix (make-string 17 ?\s))))

(defun triage-launch--preamble ()
  "Return the read-only preamble that sits above the body."
  (let ((compose (eq triage-launch--kind 'compose)))
    (concat
     (mapconcat
      #'identity
      (delq nil
            (list
             (propertize (if compose
                             "New session · What should the session do?"
                           (format "Dispatch · %s" (triage-launch--card-title)))
                         'face 'bold)
             ""
             (triage-launch--row "m" "Mode"
                                 (format "%s · %s" (triage-launch--mode-label)
                                         (triage-launch--mode-help (triage-launch--effective-mode))))
             (triage-launch--row "T" "Task"
                                 (format "%s · %s" (triage-launch--task-label)
                                         (nth 2 (assoc triage-launch--task triage-card-tasks))))
             (triage-launch--row "s" "tmux session" (triage-launch--session-text))
             (triage-launch--row "e" "Engine" (triage-launch--engine-text))
             (triage-launch--row "M" "Model" (triage-launch--model-text))
             (triage-launch--row "a" "Image"
                                 (concat (triage-launch--image-text) "   "
                                         (triage-launch--keys '(("y" . "paste")
                                                                ("D" . "drop")))))
             (triage-launch--row "A" "Advanced"
                                 (if triage-launch--advanced "shown" "hidden"))
             (triage-launch--row "d" "Directory" (triage-launch--directory-text))
             (triage-launch--row "t" "Thinking" (triage-launch--thinking-text))
             (triage-launch--row "x" "Exec model" (triage-launch--executor-text))
             (triage-launch--row "X" "Exec effort" (triage-launch--executor-effort-text))
             (concat (propertize "In the text  " 'face 'triage-muted)
                     (triage-launch--keys '(("C-c C-c" . "launch") ("C-c C-k" . "cancel") ("S-TAB" . "back"))))
             (propertize (if compose "──── Prompt ────" "──── Instruction ────")
                         'face 'shadow)))
      "\n")
     "\n")))

(defun triage-launch--draw ()
  "Redraw the read-only preamble above the body of this sheet.
The preamble carries `triage-launch-options-map', so its keys act while
point is anywhere on it and typing in the body is left alone.  Point and
the point of every window on the sheet stay in the zone they were in."
  (let* ((inhibit-read-only t)
         (text (triage-launch--preamble))
         (windows (get-buffer-window-list nil nil t))
         (spots (mapcar (lambda (pos)
                          (if (>= pos triage-launch--body-start)
                              (cons t (- pos triage-launch--body-start))
                            (cons nil (- pos (point-min)))))
                        (cons (point) (mapcar #'window-point windows)))))
    (add-text-properties
     0 (length text)
     (list 'read-only t 'keymap triage-launch-options-map
           'front-sticky t 'rear-nonsticky t)
     text)
    (delete-region (point-min) triage-launch--body-start)
    (set-marker-insertion-type triage-launch--body-start t)
    (goto-char (point-min))
    (insert text)
    (set-marker-insertion-type triage-launch--body-start nil)
    ;; The delete moved every point to the top, which would turn typing into option keys.
    (let ((places (mapcar (lambda (spot)
                            (if (car spot)
                                (+ triage-launch--body-start (cdr spot))
                              (min (+ (point-min) (cdr spot))
                                   (1- triage-launch--body-start))))
                          spots)))
      (goto-char (car places))
      (cl-mapc #'set-window-point windows (cdr places)))))

(defun triage-launch--set-mode (mode)
  "Set MODE, or leave the mode unpicked, then echo its help.
Port of setSheetMode in ui/app.js.  The body is left alone."
  (setq triage-launch--mode (triage-launch--valid mode triage-card-modes))
  (message "%s" (triage-launch--mode-help (triage-launch--effective-mode))))

(defun triage-launch--set-task (task)
  "Make TASK the task of this sheet and echo its help.
Port of setSheetTask in ui/app.js.  A sheet with answers never investigates,
because each question already decides that.  The body is left alone."
  (let ((task (or (triage-launch--valid task triage-card-tasks) "act")))
    (setq triage-launch--task
          (if (and triage-launch--answers (equal task "investigate")) "act" task))
    (message "%s" (nth 2 (assoc triage-launch--task triage-card-tasks)))))

(defun triage-launch--remember (card)
  "Keep this sheet's body and executor choices in the draft of CARD."
  (let ((draft (triage-queue-draft card)))
    (setf (triage-draft-note draft) (triage-launch--body))
    (setf (triage-draft-executor draft) (or triage-launch--executor "")
          (triage-draft-executor-thinking draft) (or triage-launch--executor-thinking ""))))

(defun triage-launch--remember-current ()
  "Keep this Dispatch sheet's text in its card's draft, when the card is queued."
  (let ((card (and triage-launch--card-id (triage-queue-find triage-launch--card-id))))
    (when card
      (triage-launch--remember card))))

(defun triage-launch--check-image-size (bytes)
  "Signal `user-error' when an image of BYTES bytes exceeds the limit."
  (when (> bytes triage-launch--max-image-bytes)
    (user-error "That image is over 10 MB")))

(defun triage-launch--read-base64 (file)
  "Return the base64 text of FILE, without line breaks."
  (condition-case nil
      (with-temp-buffer
        (set-buffer-multibyte nil)
        (insert-file-contents-literally file)
        (base64-encode-region (point-min) (point-max) t)
        (buffer-string))
    (file-error (user-error "Could not read the image"))))

(defun triage-launch--file-image (file)
  "Return the image plist for FILE, or signal `user-error'."
  (let* ((extension (downcase (or (file-name-extension file) "")))
         (media-type (cdr (assoc extension triage-launch--image-types)))
         (attributes (file-attributes file)))
    (unless media-type
      (user-error "Attach a PNG, JPEG, WebP or GIF image"))
    (when attributes
      (triage-launch--check-image-size (file-attribute-size attributes)))
    (list :media_type media-type
          :data (triage-launch--read-base64 file)
          :name (file-name-nondirectory file))))

(defun triage-launch--image-json (image)
  "Return the JSON object for IMAGE, a plist from `triage-launch--file-image'."
  `((media_type . ,(plist-get image :media_type))
    (data . ,(plist-get image :data))
    (name . ,(plist-get image :name))))

(defun triage-launch--read-model (prompt default catalog)
  "Read a model selector for PROMPT over DEFAULT and the models in CATALOG.
Return nil when DEFAULT is chosen.  Free text is accepted and trimmed."
  (let* ((models (mapcar (lambda (model)
                           (cons (alist-get 'selector model) (alist-get 'name model)))
                         (alist-get 'models catalog)))
         (completion-extra-properties
          (list :annotation-function
                (lambda (candidate)
                  (let ((name (cdr (assoc candidate models))))
                    (and name (format "  %s" name))))))
         (choice (completing-read prompt (cons default (mapcar #'car models)) nil nil)))
    (unless (equal choice default)
      (triage-launch--nonempty choice))))

(defun triage-launch--read-fixed (prompt rows)
  "Read a choice from ROWS through PROMPT with one mnemonic key.
Each row is (LABEL VALUE) or (LABEL VALUE HELP).  Every label gets its
key from its first letters, the way Magit's dispatch menus key their
commands, and PROMPT shows each key.  HELP reaches the `?' help.
Return the VALUE of the row the picked key names."
  (let* ((keys (triage-card-choice-keys (mapcar #'car rows)))
         (picked (read-multiple-choice
                  prompt
                  (cl-mapcar (lambda (key row)
                               (if (nth 2 row)
                                   (list key (car row) (nth 2 row))
                                 (list key (car row))))
                             keys rows))))
    (nth 1 (nth (cl-position (car picked) keys) rows))))

(defun triage-launch--read-quick-model (default catalog)
  "Read a model for the Model row, one key for the top models in CATALOG.
DEFAULT is the label of the daemon default.  The quick picks are CATALOG's
top selectors that it lists, then Search, which asks over every model.
Return nil for the daemon default, else the picked selector."
  (let ((top (seq-filter (lambda (selector)
                           (triage-launch--find-model catalog selector))
                         (append (alist-get 'top catalog) nil))))
    (if (null top)
        (triage-launch--read-model "Model: " default catalog)
      (let ((pick (triage-launch--read-fixed
                   "Model"
                   (append
                    (mapcar
                     (lambda (selector)
                       (list selector selector
                             (alist-get 'name
                                        (triage-launch--find-model catalog selector))))
                     top)
                    (list (list "Search" 'search))))))
        (cond ((eq pick 'search) (triage-launch--read-model "Model: " default catalog))
              ((equal pick (alist-get 'default catalog)) nil)
              (t pick))))))

(defun triage-launch--read-level (prompt default levels)
  "Read a thinking level for PROMPT from DEFAULT and LEVELS.
Return nil when DEFAULT is chosen."
  (triage-launch--read-fixed
   prompt
   (cons (list default nil)
         (mapcar (lambda (level) (list level level)) levels))))

(defun triage-launch--launch-fields (card)
  "Return the launch fields that a Dispatch request sends for CARD."
  (let ((note (string-trim (triage-draft-note (triage-queue-draft card)))))
    (append
     `((mode . ,(triage-launch--effective-mode))
       (task . ,triage-launch--task)
       (note . ,(triage-launch--or-null note))
       (engine . ,(triage-launch--or-null triage-launch--engine))
       (model . ,(triage-launch--or-null triage-launch--model))
       (thinking . ,(triage-launch--or-null triage-launch--thinking)))
     (when triage-launch--image
       `((image . ,(triage-launch--image-json triage-launch--image))))
     (when (equal (triage-launch--effective-mode) "plan-into")
       `((executor . ,(triage-launch--or-null triage-launch--executor))
         (executor_thinking . ,(triage-launch--or-null triage-launch--executor-thinking)))))))

(defun triage-launch--submit-dispatch ()
  "Launch the Dispatch sheet's card.  Port of submitDispatch in ui/app.js."
  (let ((card (triage-queue-find triage-launch--card-id)))
    (if (not card)
        (message "This card is no longer in the queue.")
      (triage-launch--remember card)
      (let* ((launch (triage-launch--launch-fields card))
             (answers triage-launch--answers)
             (option triage-launch--option)
             (done
              (cond
               (answers
                (triage-queue-act
                 card "answer"
                 (append `((answers . ,(vconcat (mapcar (lambda (answer) (or answer :null))
                                                        answers))))
                         launch)))
               (option
                (triage-queue-act
                 card "answer"
                 (append `((option . ,option) (text . :null)) launch)))
               (t
                (triage-queue-act
                 card "dispatch-new"
                 launch)))))
        (when done
          (kill-buffer (current-buffer)))))))

(cl-defun triage-start-session (prompt &key cwd session engine model thinking
                                      mode task note executor executor-thinking
                                      image request-id then else)
  "Start a session through the daemon and return its request process.
PROMPT is the task.  CWD, SESSION, ENGINE, MODEL and THINKING set launch
options.  A CWD under the home directory goes out as ~/..., which the daemon
reads as its own home.  A non-nil NOTE dispatches PROMPT as context with NOTE
as the direction from the user.
MODE, TASK, EXECUTOR, EXECUTOR-THINKING and IMAGE match `/v1/sessions'.
A nil MODE uses the daemon engine's default.
THEN receives a successful response and ELSE receives status and message."
  (when (string-empty-p (string-trim prompt))
    (user-error "Type what the session should do"))
  (when (and mode (not (triage-launch--valid mode triage-card-modes)))
    (user-error "Invalid session mode: %S" mode))
  (when (and task (not (triage-launch--valid task triage-card-tasks)))
    (user-error "Invalid session task: %S" task))
  (let* ((key (list prompt cwd session engine model thinking mode task note
                    executor executor-thinking image))
         (rid (or request-id
                  (if (equal key triage-launch--start-request-body)
                      triage-launch--start-request-id
                    (setq triage-launch--start-request-body key
                          triage-launch--start-request-id
                          (format "%d-%d" (truncate (* 1000 (float-time)))
                                  (random 100000000)))))))
    (triage-api-request
     'post "/v1/sessions"
     :body (append
            `((prompt . ,prompt)
              (cwd . ,(triage-launch--or-null (and cwd (abbreviate-file-name cwd))))
              (session . ,(triage-launch--or-null session))
              (engine . ,(triage-launch--or-null engine))
              (model . ,(triage-launch--or-null model))
              (thinking . ,(triage-launch--or-null thinking))
              (mode . ,(triage-launch--or-null mode))
              (note . ,(or note "")))
            (when (equal (or mode (triage-launch--effective-mode)) "plan-into")
              `((executor . ,(triage-launch--or-null executor))
                (executor_thinking . ,(triage-launch--or-null executor-thinking))))
            (when rid `((request_id . ,rid)))
            (when task `((task . ,task)))
            (when image `((image . ,(triage-launch--image-json image)))))
     :then (lambda (response)
             (when (equal rid triage-launch--start-request-id)
               (setq triage-launch--start-request-id nil
                     triage-launch--start-request-body nil))
             (when then (funcall then response)))
     :else (lambda (status message)
             (when else (funcall else status message))))))

(defun triage-launch--submit-session ()
  "Start the session that a New session or context Dispatch sheet describes.
The daemon does the launch, so the sheet closes at once and the echo area
reports the result.  The sheet waits hidden under another name until the
daemon answers, which frees its name for the next sheet.  A failed launch
shows it again with its text and options.  Port of startSession in
ui/app.js."
  (let* ((context (eq triage-launch--kind 'context))
         (prompt (if context triage-launch--context (string-trim (triage-launch--body))))
         (mode (triage-launch--effective-mode))
         (task (or (triage-launch--valid triage-launch--task triage-card-tasks) "fix"))
         (buffer (current-buffer))
         (name (buffer-name))
         (window (get-buffer-window buffer)))
    (when (string-empty-p prompt)
      (user-error "Type what the session should do"))
    (setq triage-launch--task task)
    (unless context
      (setq triage-launch--last-compose-mode
            (triage-launch--valid triage-launch--mode triage-card-modes)
            triage-launch--last-compose-task task))
    (triage-start-session
     prompt
     :cwd triage-launch--cwd
     :session triage-launch--session
     :engine triage-launch--engine
     :model triage-launch--model
     :thinking triage-launch--thinking
     :mode mode
     :task task
     :note (and context (string-trim (triage-launch--body)))
     :executor triage-launch--executor
     :executor-thinking triage-launch--executor-thinking
     :image triage-launch--image
     :then (lambda (response)
             (setq triage-launch--start-request-id nil
                   triage-launch--start-request-body nil)
             (when (buffer-live-p buffer)
               (kill-buffer buffer))
             (message "%s"
                      (cond ((alist-get 'starting response) "Starting the session.")
                            (t (format "Started · %s" (alist-get 'pane response))))))
     :else (lambda (_status message)
             (when (buffer-live-p buffer)
               (with-current-buffer buffer
                 (rename-buffer name t))
               (display-buffer buffer))
             (message "%s" (propertize message 'face 'error))))
    (message "Starting…")
    (rename-buffer (concat " " name) t)
    (when (window-live-p window)
      (quit-window nil window))))

(defun triage-launch-submit ()
  "Launch the card, the context or the New session that the sheet describes."
  (interactive)
  (if (eq triage-launch--kind 'dispatch)
      (triage-launch--submit-dispatch)
    (triage-launch--submit-session)))

(defun triage-launch-cancel ()
  "Close the sheet without launching.
A Dispatch sheet keeps its text in its card's draft.  The other sheets
keep their text in their buffers for the next time they open."
  (interactive)
  (let ((kill (eq triage-launch--kind 'dispatch))
        (window (get-buffer-window)))
    (when kill
      (triage-launch--remember-current))
    (cond (window (quit-window kill window))
          (kill (kill-buffer)))))

(defun triage-launch-edit ()
  "Move point from the option rows into the body, back where it left."
  (interactive)
  (when (< (point) triage-launch--body-start)
    (goto-char (if triage-launch--body-offset
                   (min (point-max) (+ triage-launch--body-start triage-launch--body-offset))
                 (point-max)))))

(defun triage-launch-options ()
  "Move point to the option rows, where one key edits an option."
  (interactive)
  (when (>= (point) triage-launch--body-start)
    (setq triage-launch--body-offset (- (point) triage-launch--body-start)))
  (goto-char (point-min)))

(cl-defun triage-launch-dispatch (card mode task &key option answers)
  "Open the Dispatch sheet for CARD in MODE and TASK and show it.
OPTION is the index of the option that the card's answer picks.  ANSWERS is
the vector of answers to a finding's questions.  Point starts on the option
rows.  Port of
openDispatch in ui/app.js."
  (let ((buffer (get-buffer-create triage-launch--dispatch-buffer)))
    (with-current-buffer buffer
      (triage-launch--remember-current)
      (unless (derived-mode-p 'triage-launch-mode)
        (triage-launch-mode))
      (let* ((engine (cond ((triage-card-ompsdk-id card) "ompsdk")
                           (t triage-launch--last-dispatch-engine)))
             (draft (triage-queue-draft card)))
        (unless (equal triage-launch--engine engine)
          (setq triage-launch--model nil
                triage-launch--thinking nil))
        (setq triage-launch--kind 'dispatch
              triage-launch--card-id (alist-get 'id card)
              triage-launch--engine engine
              triage-launch--option option
              triage-launch--answers answers
              triage-launch--executor (triage-launch--nonempty (triage-draft-executor draft))
              triage-launch--executor-thinking
              (triage-launch--nonempty (triage-draft-executor-thinking draft))
              triage-launch--catalogs nil
              triage-launch--catalog-waiters nil
              triage-launch--generation (1+ triage-launch--generation))
        (triage-launch--set-body (triage-draft-note draft))
        (triage-launch--set-mode mode)
        (triage-launch--set-task task)
        (triage-launch--draw)
        (triage-launch--with-catalog engine (lambda (_catalog) (triage-launch--draw)))))
    (pop-to-buffer buffer)
    (with-current-buffer buffer
      (goto-char (point-min)))))

;;;###autoload
(defun triage-launch-context (context cwd &optional engine)
  "Open a Dispatch sheet that sends CONTEXT from CWD and show it.
CONTEXT is an Org heading, a mail thread or other text captured in
Emacs.  The body is the direction from the user.  ENGINE names the
launch engine.  The sheet asks before it replaces a direction typed for
another context.  Point starts on the option rows."
  (let ((buffer (get-buffer-create triage-launch--context-buffer)))
    (with-current-buffer buffer
      (unless (derived-mode-p 'triage-launch-mode)
        (triage-launch-mode))
      (let ((same (equal context triage-launch--context))
            (body (triage-launch--body)))
        (when (and triage-launch--context (not same)
                   (not (string-empty-p (string-trim body)))
                   (not (y-or-n-p "Replace the Dispatch draft? ")))
          (user-error "Dispatch draft kept"))
        (setq triage-launch--kind 'context
              triage-launch--context context
              triage-launch--cwd cwd
              triage-launch--engine engine
              triage-launch--model nil
              triage-launch--thinking nil
              triage-launch--session nil
              triage-launch--image nil
              triage-launch--executor nil
              triage-launch--executor-thinking nil
              triage-launch--catalogs nil
              triage-launch--catalog-waiters nil
              triage-launch--generation (1+ triage-launch--generation))
        (unless same
          (triage-launch--set-body ""))
        (triage-launch--set-mode (and same triage-launch--mode))
        (triage-launch--set-task (if same triage-launch--task "fix")))
      (triage-launch--load-tmux-sessions)
      (triage-launch--draw)
      (triage-launch--with-catalog engine (lambda (_catalog) (triage-launch--draw))))
    (pop-to-buffer buffer)
    (with-current-buffer buffer
      (goto-char (point-min)))))

(defun triage-launch--load-tmux-sessions ()
  "Load the tmux sessions and directories for a session launch.
The request runs in the background and redraws the sheet when it
answers.  A failed request leaves the lists as they were."
  (let ((buffer (current-buffer)))
    (triage-api-request
     'get "/v1/tmux-sessions"
     :then (lambda (data)
             (when (buffer-live-p buffer)
               (with-current-buffer buffer
                 (setq triage-launch--tmux-sessions (alist-get 'sessions data)
                       triage-launch--tmux-default (alist-get 'default data)
                       triage-launch--directories (alist-get 'directories data))
                 (triage-launch--draw))))
     :else #'ignore)))

;;;###autoload
(defun triage-new-session ()
  "Open the New session sheet.  Port of openCompose in ui/app.js.
A prompt left there by a cancel is still in the sheet.  Point starts in
the prompt."
  (interactive)
  (let ((buffer (get-buffer-create triage-launch--compose-buffer)))
    (with-current-buffer buffer
      (unless (derived-mode-p 'triage-launch-mode)
        (triage-launch-mode))
      (setq triage-launch--kind 'compose
            triage-launch--mode (triage-launch--valid triage-launch--last-compose-mode triage-card-modes)
            triage-launch--task
            (or (triage-launch--valid triage-launch--last-compose-task triage-card-tasks)
                "fix")
            triage-launch--last-compose-mode triage-launch--mode
            triage-launch--last-compose-task triage-launch--task
            triage-launch--catalogs nil
            triage-launch--catalog-waiters nil
            triage-launch--generation (1+ triage-launch--generation))
      (triage-launch--load-tmux-sessions)
      (triage-launch--draw)
      (triage-launch--with-catalog triage-launch--engine
                                   (lambda (_catalog) (triage-launch--draw))))
    (pop-to-buffer buffer)
    (with-current-buffer buffer
      (triage-launch-edit))))

;;;###autoload
(defun triage-model-selectors (engine)
  "Return the daemon's model selectors for ENGINE."
  (delq nil
        (mapcar (lambda (model) (alist-get 'selector model))
                (alist-get 'models
                           (triage-api-request-sync
                            'get (format "/v1/models?engine=%s"
                                         (url-hexify-string engine)))))))

(defun triage-launch-set-mode ()
  "Choose the mode of the launch sheet."
  (interactive)
  (let ((mode (triage-launch--read-fixed
               "Mode"
               (mapcar (lambda (row)
                         (list (cadr row) (car row) (triage-launch--mode-help (car row))))
                       (triage-launch--offered-modes)))))
    (triage-launch--set-mode mode)
    (when (eq triage-launch--kind 'compose)
      (setq triage-launch--last-compose-mode mode))
    (triage-launch--draw)))

(defun triage-launch-set-task ()
  "Choose the task of the launch sheet.
A sheet with answers cannot investigate, because each question decides that."
  (interactive)
  (let* ((rows (seq-remove
                (lambda (row)
                  (and triage-launch--answers (equal (car row) "investigate")))
                triage-card-tasks))
         (task (triage-launch--read-fixed
                "Task"
                (mapcar (lambda (row) (list (cadr row) (car row) (nth 2 row)))
                        rows))))
    (triage-launch--set-task task)
    (when (eq triage-launch--kind 'compose)
      (setq triage-launch--last-compose-task task))
    (triage-launch--draw)))

(defun triage-launch-set-engine ()
  "Choose the engine of the launch sheet, or Default."
  (interactive)
  (triage-launch--require "e")
  (let ((engine (triage-launch--read-fixed
                 "Engine"
                 '(("Default" nil) ("omp" "omp") ("ompsdk" "ompsdk") ("dsh" "dsh")))))
    (setq triage-launch--engine engine
          triage-launch--model nil
          triage-launch--thinking nil
          triage-launch--executor nil
          triage-launch--executor-thinking nil)
    (triage-launch--set-mode triage-launch--mode)
    (when (eq triage-launch--kind 'dispatch)
      (setq triage-launch--last-dispatch-engine engine))
    (triage-launch--draw)
    (triage-launch--with-catalog engine (lambda (_catalog) (triage-launch--draw)))))

(defun triage-launch-set-model ()
  "Choose the model of the launch sheet."
  (interactive)
  (triage-launch--require "M")
  (let ((engine triage-launch--engine))
    (triage-launch--with-catalog
     engine
     (lambda (catalog)
       (when (equal engine triage-launch--engine)
         (let* ((model (triage-launch--read-quick-model
                        (triage-launch--model-default) catalog))
                (selector (or model (car (triage-launch--default-pick catalog)))))
           (setq triage-launch--model model)
           (unless (member triage-launch--thinking
                           (triage-card-effort-levels catalog selector))
             (setq triage-launch--thinking nil))
           (triage-launch--draw)))))))

(defun triage-launch-set-thinking ()
  "Choose the thinking level of the launch sheet."
  (interactive)
  (triage-launch--require "t")
  (let ((engine triage-launch--engine))
    (triage-launch--with-catalog
     engine
     (lambda (catalog)
       (when (equal engine triage-launch--engine)
         (let ((choice (triage-launch--read-level
                        "Thinking: " (triage-launch--thinking-default)
                        (triage-card-effort-levels
                         catalog (or triage-launch--model
                                     (car (triage-launch--default-pick catalog)))))))
           (setq triage-launch--thinking choice)
           (triage-launch--draw)))))))

(defun triage-launch-set-executor ()
  "Choose the execution model for plan-into, or Default."
  (interactive)
  (triage-launch--require "x")
  (let ((engine triage-launch--engine))
    (triage-launch--with-catalog
     engine
     (lambda (catalog)
       (when (equal engine triage-launch--engine)
         (let* ((executor (triage-launch--read-model
                           "Execution model: " (triage-launch--executor-default) catalog))
                (selector (or executor (alist-get 'default_executor catalog))))
           (setq triage-launch--executor executor)
           (unless (member triage-launch--executor-thinking
                           (triage-card-effort-levels catalog selector))
             (setq triage-launch--executor-thinking nil))
           (triage-launch--draw)))))))

(defun triage-launch-set-executor-effort ()
  "Choose the execution effort for plan-into."
  (interactive)
  (triage-launch--require "X")
  (let ((engine triage-launch--engine))
    (triage-launch--with-catalog
     engine
     (lambda (catalog)
       (when (equal engine triage-launch--engine)
         (let ((choice (triage-launch--read-level
                        "Execution effort: " (triage-launch--executor-effort-default)
                        (triage-card-effort-levels
                         catalog (or triage-launch--executor
                                     (alist-get 'default_executor catalog))))))
           (setq triage-launch--executor-thinking choice)
           (triage-launch--draw)))))))

(defun triage-launch-set-directory ()
  "Choose the working directory of a session launch."
  (interactive)
  (triage-launch--require "d")
  (let* ((default "Default (Home directory)")
         (choice (completing-read "Directory: " (cons default triage-launch--directories)
                                  nil nil)))
    (setq triage-launch--cwd
          (unless (equal choice default)
            (triage-launch--nonempty choice)))
    (triage-launch--draw)))

(defun triage-launch-set-session ()
  "Choose the tmux session of a session launch."
  (interactive)
  (triage-launch--require "s")
  (let* ((default (triage-launch--default-label triage-launch--tmux-default))
         (choice (completing-read "tmux session: " (cons default triage-launch--tmux-sessions)
                                  nil t)))
    (setq triage-launch--session (unless (equal choice default) choice))
    (triage-launch--draw)))

(defun triage-launch-attach-image ()
  "Attach a PNG, JPEG, WebP or GIF image from a file to the sheet."
  (interactive)
  (let ((file (read-file-name "Image: " nil nil t)))
    (setq triage-launch--image (triage-launch--file-image file))
    (triage-launch--draw)))

(defun triage-launch-paste-image ()
  "Attach the PNG image on the clipboard to the sheet."
  (interactive)
  (let ((data (and (display-graphic-p)
                   (gui-get-selection 'CLIPBOARD 'image/png))))
    (unless data
      (user-error "The clipboard holds no PNG image"))
    (triage-launch--check-image-size (length data))
    (setq triage-launch--image (list :media_type "image/png"
                                     :data (base64-encode-string data t)
                                     :name "clipboard.png"))
    (triage-launch--draw)))

(defun triage-launch-drop-image ()
  "Remove the attached image from the sheet."
  (interactive)
  (setq triage-launch--image nil)
  (triage-launch--draw))

(defvar-keymap triage-launch-mode-map
  :parent text-mode-map
  "C-c C-c" #'triage-launch-submit
  "C-c C-k" #'triage-launch-cancel
  "C-c C-o" #'triage-launch-options
  "<backtab>" #'triage-launch-options)

(define-derived-mode triage-launch-mode text-mode "Triage-Launch"
  "Major mode for the triage Dispatch and New session sheets.
The top of the buffer is a read-only preamble that lists the options.
There one key changes an option:
\\{triage-launch-options-map}
The body below it is the instruction or the prompt.  There
\\<triage-launch-mode-map>\\[triage-launch-submit] launches and \\[triage-launch-cancel] cancels.  \\[triage-launch-options] returns to options."
  (triage-render-setup-view)
  ;; The rows carry their own wrap prefix, which this mode would replace.
  (visual-wrap-prefix-mode -1)
  (setq triage-launch--body-start (point-min-marker)))

(provide 'triage-launch)
;;; triage-launch.el ends here
