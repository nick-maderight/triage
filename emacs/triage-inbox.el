;;; triage-inbox.el --- Live card deck for the triage inbox -*- lexical-binding: t; -*-

;;; Commentary:

;; The deck shows one queued card at a time in the `*triage*' buffer.
;; It ports the queue handling, pick, primary and action logic from
;; ui/app.js.  Card drawing lives in triage-render.el.  Every card action
;; goes through `triage-queue-act', which applies it optimistically.
;;
;; Keys come from `triage-card-actions', so the keymap, the dock and the
;; `?' menu cannot drift apart.

;;; Code:

(require 'cl-lib)
(require 'magit-section)
(require 'transient)
(require 'triage-api)
(require 'triage-card)
(require 'triage-queue)
(require 'triage-render)
(require 'triage-launch)
(require 'triage-peek)
(require 'triage-history)

(declare-function mwheel-scroll "mwheel" (event &optional arg))

(defmacro triage-inbox--with-deck (&rest body)
  "Run BODY in the `*triage*' buffer when it is a live deck."
  (declare (indent 0) (debug t))
  `(when-let* ((buf (get-buffer "*triage*")))
     (with-current-buffer buf
       (when (derived-mode-p 'triage-inbox-mode)
         ,@body))))

(defvar-local triage-inbox--idx 0
  "Index of the shown card in `triage-queue-cards'.")

(defvar-local triage-inbox--shown-id nil
  "Id of the card the deck last drew.")

(defvar-local triage-inbox--shown-card nil
  "Card the deck last drew.")

(defvar-local triage-inbox--width nil
  "Text width the deck was last drawn for.")

(defvar-local triage-inbox--drawn-stale nil
  "Value of `triage-queue-client-stale' the deck was last drawn with.")

(defvar-local triage-inbox--ids nil
  "Card ids of the deck at the last update.")

(defvar-local triage-inbox--history
  (list :today nil :last-at nil :error nil :loaded nil :loading nil)
  "Summary of today's handled cards.
A plist with :today (the count), :last-at (milliseconds), :error,
:loaded and :loading.")

(defvar triage-inbox-mode-map
  (let ((map (define-keymap :parent magit-section-mode-map)))
    (dolist (entry triage-card-actions)
      (let ((spec (cdr entry)))
        (keymap-set map (plist-get spec :key) (plist-get spec :command))))
    (dolist (digit (number-sequence 1 9))
      (keymap-set map (number-to-string digit) #'triage-inbox-pick))
    (keymap-set map "RET" #'triage-inbox-primary)
    (dolist (key '("j" "<right>"))
      (keymap-set map key #'triage-inbox-next))
    (dolist (key '("k" "<left>"))
      (keymap-set map key #'triage-inbox-previous))
    (keymap-set map "g" #'triage-inbox-refresh)
    (keymap-set map "h" #'triage-history)
    (keymap-set map "c" #'triage-new-session)
    (keymap-set map "E" #'triage-inbox-edit-draft)
    (keymap-set map "?" #'triage-inbox-menu)
    (keymap-set map "q" #'quit-window)
    (keymap-set map "<remap> <mwheel-scroll>" #'triage-inbox-wheel)
    (keymap-set map "F" #'triage-inbox-filter)
    (keymap-set map "G" #'triage-inbox-acknowledge-list)
    map)
  "Keymap for `triage-inbox-mode'.
Every card key comes from `triage-card-actions', so the keys match the table.")

(define-derived-mode triage-inbox-mode magit-section-mode "Triage"
  "Major mode for the triage card deck in the `*triage*' buffer."
  (triage-render-setup-view)
  ;; This uses the size hook alone, as `triage-render-setup-view' explains.
  (add-hook 'window-size-change-functions #'triage-inbox--resized 90 t)
  (add-hook 'window-configuration-change-hook #'triage-inbox--pin-later nil t)
  (add-hook 'pre-command-hook #'triage-inbox--pin-leave nil t)
  (add-hook 'post-command-hook #'triage-inbox--track nil t)
  (add-hook 'quit-window-hook #'triage-inbox--pin-quit nil t)
  ;; The stretch lines the header up with the centered text below it.
  (setq-local header-line-format
              (list (propertize " " 'display '(space :align-to 0))
                    '(:eval (triage-inbox--header-line)))))

;;; State helpers

(defun triage-inbox--guarded-p ()
  "Return non-nil during the deck's remote-handling guard."
  (< (float-time) triage-queue--remote-until))

(defun triage-inbox--step (card)
  "Return the current question step of CARD."
  (triage-draft-step (triage-queue-draft card)))

(defun triage-inbox--track ()
  "Tell the daemon which card action the last command ran.
The daemon counts the action's name in its usage metrics."
  (when-let* ((row (seq-find (lambda (row)
                               (eq (plist-get (cdr row) :command) this-command))
                             triage-card-actions)))
    (triage-api-request 'post "/v1/usage"
      :body `((client . "emacs") (device . "desktop") (input . "key")
              (name . ,(symbol-name (car row))))
      :else #'ignore)))
(defun triage-inbox--offers-p (id)
  "Return non-nil when action ID is available on the shown card.
Inspect the deck in its buffer, independent of the caller's buffer."
  (when-let* ((buf (get-buffer "*triage*")))
    (with-current-buffer buf
      (when-let* ((card triage-inbox--shown-card))
        (triage-card-offers-p card id (triage-inbox--step card))))))

(defun triage-inbox--card (&optional id)
  "Return the shown card and check offered action ID.
Signal `user-error' when no card is shown or ID is not offered."
  (let ((card triage-inbox--shown-card))
    (unless card
      (user-error "No card is shown"))
    (when (and id (not (triage-card-offers-p card id (triage-inbox--step card))))
      (user-error "%s is not offered on this card"
                  (or (triage-card-label card id (triage-inbox--step card))
                      (symbol-name id))))
    card))

(defun triage-inbox--command (id)
  "Return the command bound to the action ID in `triage-card-actions'."
  (or (plist-get (cdr (assq id triage-card-actions)) :command)
      (error "No command for triage action %s" id)))

(defun triage-inbox--or-null (string)
  "Return STRING, or :null when it is empty."
  (if (string-empty-p string) :null string))

(defun triage-inbox--note-value (draft)
  "Return the trimmed note of DRAFT, or :null when it is blank."
  (triage-inbox--or-null (string-trim (triage-draft-note draft))))


(defun triage-inbox--act (card verb body)
  "Send VERB with BODY for CARD through the optimistic queue action.
Signal a `user-error' when CARD is no longer in the queue."
  (let ((sent (triage-queue-act card verb body)))
    (unless (or sent (triage-queue-find (alist-get 'id card)))
      (user-error "This card is no longer in the queue"))
    sent))

(defun triage-inbox--set-history (&rest args)
  "Merge the key and value pairs in ARGS into the history summary."
  (let ((summary (copy-sequence triage-inbox--history)))
    (while args
      (setq summary (plist-put summary (pop args) (pop args))))
    (setq triage-inbox--history summary)))

;;; Queue update, port of applyQueue

(defun triage-inbox--on-update ()
  "Fold the latest queue into the open deck, as applyQueue does in app.js."
  (triage-inbox--with-deck
    (triage-inbox--apply)))

(defun triage-inbox--apply ()
  "Update the deck state from `triage-queue-cards' and redraw when needed."
  (let* ((cards triage-queue-cards)
         (ids (mapcar (lambda (card) (alist-get 'id card)) cards))
         (old-id triage-inbox--shown-id)
         (old-card triage-inbox--shown-card)
         (old-idx triage-inbox--idx)
         (old-ids triage-inbox--ids)
         (pos (and old-id
                   (cl-position old-id cards
                                :key (lambda (card) (alist-get 'id card))
                                :test #'equal)))
         (idx old-idx)
         (hidden-old (and old-id
                          (cl-find old-id triage-queue-hidden
                                   :key (lambda (card) (alist-get 'id card))
                                   :test #'equal)))
         (remote-title nil))
    (cond
     (pos
      (setq idx pos))
     (hidden-old
      (setq idx 0))
     (old-id
      ;; The card left the deck. The next one that stayed takes its place.
      (when-let* ((next (cl-find-if (lambda (id) (member id ids))
                                    (nthcdr old-idx old-ids))))
        (setq idx (cl-position next ids :test #'equal)))
      (unless (gethash old-id triage-queue--inflight)
        (setq remote-title (triage-card-title-of old-card)))))
    (setq idx (max 0 (min idx (1- (length cards)))))
    (setq triage-inbox--idx idx
          triage-inbox--ids ids)
    (when (null cards)
      (when old-ids
        (triage-inbox--set-history :loaded nil :error nil))
      (unless (or (plist-get triage-inbox--history :loaded)
                  (plist-get triage-inbox--history :loading))
        (triage-inbox--load-history)))
    (when remote-title
      (setq triage-queue--remote-until (+ (float-time) 0.5))
      (message "Handled elsewhere · %s" remote-title))
    (let ((new-id (alist-get 'id (nth idx cards))))
      (if (and new-id (equal new-id old-id)
               (eq triage-inbox--drawn-stale triage-queue-client-stale))
          ;; Card data never changes under an id, so the deck keeps its drawing.
          (progn
            (setq triage-inbox--shown-card (nth idx cards))
            (force-mode-line-update))
        (triage-inbox--render)))))

;;; History summary

(defun triage-inbox--last-at (body)
  "Return the newest swipe time in the history BODY, in milliseconds."
  (cl-loop for row in (alist-get 'cards body)
           for at = (alist-get 'at_ms (alist-get 'swipe row))
           when at maximize at))

(defun triage-inbox--load-history ()
  "Fetch today's handled count for the empty deck."
  (triage-inbox--set-history :loading t)
  (triage-history-fetch
   (lambda (body)
     (triage-inbox--with-deck
       (triage-inbox--set-history
        :today (alist-get 'today_count body)
        :last-at (triage-inbox--last-at body)
        :error nil :loaded t :loading nil)
       (triage-inbox--render)))
   (lambda (_status text)
     (triage-inbox--with-deck
       (triage-inbox--set-history :error text :loaded t :loading nil)
       (triage-inbox--render)))))

;;; Drawing

(defun triage-inbox--offline-p ()
  "Return non-nil when the deck is empty and the daemon is unreachable."
  (and (null triage-queue-cards)
       (eq triage-queue-connection 'reconnecting)
       (or (not triage-queue-initialized)
           (and triage-queue-unreachable-since
                (> (- (float-time) triage-queue-unreachable-since) 4)))))

(defun triage-inbox--action-fn (card)
  "Return a callback for CARD's buttons in `triage-render-card'.
Map action ids to command thunks.  Option picks arrive as `(pick . INDEX)',
review rows as `(step . INDEX)', files as `(file . INDEX)' and a
multi-select step's Next as `next'."
  (lambda (id)
    (pcase id
      (`(show . ,shown-id) (lambda () (triage-inbox--show-id shown-id)))
      (`(pick . ,i) (lambda () (triage-inbox--pick card i)))
      (`(step . ,k) (lambda () (triage-inbox--go-step card k)))
      (`(file . ,i) (lambda () (triage-inbox--view-file card i)))
      ('next (lambda () (triage-inbox--primary-step card)))
      ('send-answers (lambda () (triage-inbox--send-answers card)))
      ('acknowledge-list (lambda () (triage-inbox-acknowledge-list)))
      ('edit-draft (lambda () (triage-inbox--edit-draft card (triage-card-draft-index card))))
      (_ (let ((command (triage-inbox--command id)))
           (lambda () (funcall command)))))))

(defun triage-inbox--hints (pairs)
  "Return PAIRS, each (KEY . TEXT), as one line of key hints."
  (mapconcat (lambda (pair)
               (concat (propertize (car pair) 'font-lock-face 'triage-key)
                       " " (cdr pair)))
             pairs "   "))

(defun triage-inbox--insert-history ()
  "Insert the history lines of the empty deck."
  (let ((failure (plist-get triage-inbox--history :error)))
    (cond
     (failure
      (insert (propertize (format "History unavailable: %s" failure)
                          'font-lock-face 'triage-status-negative)
              "\n"))
     ((not (plist-get triage-inbox--history :loaded))
      (insert (propertize "Loading recent history…" 'font-lock-face 'triage-muted)
              "\n"))
     (t
      (insert (format "Handled today: %d\n"
                      (or (plist-get triage-inbox--history :today) 0)))
      (insert (format "Last handled: %s\n"
                      (if-let* ((at (plist-get triage-inbox--history :last-at)))
                          (triage-card-clock at (float-time))
                        "No recent history.")))))))

(defun triage-inbox--insert-empty ()
  "Insert the empty deck: inbox zero, recent history and key hints."
  (insert (propertize "Inbox zero" 'font-lock-face 'triage-title) "\n")
  (insert (propertize "Nothing is waiting on you." 'font-lock-face 'triage-muted)
          "\n\n")
  (triage-inbox--insert-history)
  (insert "\n")
  (dolist (row '(("ask" . "Choose an answer")
                 ("plan" . "Review a plan")
                 ("finding" . "Review suggested work")
                 ("info" . "Read a result")))
    (insert (propertize (format "%-9s" (car row)) 'font-lock-face 'triage-muted)
            (cdr row) "\n"))
  (insert "\n"
          (triage-inbox--hints '(("c" . "new session") ("h" . "history")
                                 ("g" . "refresh") ("?" . "keys")))
          "\n"))

(defun triage-inbox--insert-offline ()
  "Insert the view shown while the daemon is unreachable."
  (insert (propertize "Daemon unreachable" 'font-lock-face 'triage-status-negative)
          "\n")
  (insert (propertize "Retrying automatically." 'font-lock-face 'triage-muted)
          "\n\n")
  (triage-render-button "Retry now" "g" nil #'triage-inbox-refresh)
  (insert "\n"))

(defun triage-inbox--insert-stale ()
  "Insert the warning that the daemon was built from other client code."
  (insert (propertize "Client differs from the daemon" 'font-lock-face 'triage-status-negative)
          "\n")
  (insert (propertize "This Emacs loaded Triage code the daemon was not built from. Its cards can offer actions the daemon refuses."
                      'font-lock-face 'triage-muted)
          "\n")
  (insert (propertize (format "Update %s to the daemon's commit, then run M-x triage-reload."
                              (abbreviate-file-name
                               (file-name-directory (symbol-file 'triage-api-url 'defun))))
                      'font-lock-face 'triage-muted)
          "\n\n"))

(defun triage-inbox--render ()
  "Redraw the deck for the card at `triage-inbox--idx'.
Point and window starts survive a redraw of the same card.  Any other
redraw starts at the top."
  (unless (derived-mode-p 'triage-inbox-mode)
    (error "Refusing to draw Triage into %s" (buffer-name)))
  (let* ((cards triage-queue-cards)
         (idx (max 0 (min triage-inbox--idx (1- (length cards)))))
         (card (nth idx cards))
         (id (alist-get 'id card))
         (same (and id (equal id triage-inbox--shown-id)))
         (pos (point))
         (windows (get-buffer-window-list (current-buffer) nil t))
         (starts (mapcar (lambda (window) (cons window (window-start window)))
                         windows)))
    (setq triage-inbox--idx idx
          triage-inbox--shown-id id
          triage-queue-shown-id id
          triage-inbox--shown-card card
          triage-inbox--drawn-stale triage-queue-client-stale
          triage-inbox--width (triage-render--width))
    (let ((inhibit-read-only t))
      (erase-buffer)
      (setq magit-root-section nil)
      (magit-insert-section (triage-inbox-root)
        (insert "\n")
        (when triage-queue-client-stale
          (triage-inbox--insert-stale))
        (cond
         (card (triage-render-card card (triage-queue-draft card)
                                   (triage-inbox--action-fn card)))
         ((triage-inbox--offline-p) (triage-inbox--insert-offline))
         ((not triage-queue-initialized)
          (insert (propertize "Loading inbox…" 'font-lock-face 'triage-muted) "\n"))
         (t (triage-inbox--insert-empty)))))
    (if same
        (progn
          (goto-char (min pos (point-max)))
          (dolist (entry starts)
            (set-window-start (car entry) (min (cdr entry) (point-max)) t)))
      (goto-char (point-min))
      (dolist (window windows)
        (set-window-start window (point-min) t)))
    (if inhibit-redisplay
        (triage-inbox--pin-later)
      (triage-inbox--pin-sync))
    (force-mode-line-update)))

;;; Pinned actions

(defvar tab-bar-history-omit)

(defvar-local triage-inbox--pin-timer nil
  "Timer that updates the pinned windows, or nil when none waits.")

(defconst triage-inbox--pin-parameters
  '((no-other-window . t) (no-delete-other-windows . t)
    (mode-line-format . none) (header-line-format . none))
  "Window parameters of a pinned window, besides `triage-pin'.")

(defun triage-inbox--pin-of (deck)
  "Return the pinned window under the window DECK, or nil."
  (let ((pin (window-next-sibling deck)))
    (and pin (eq (window-parameter pin 'triage-pin) deck) pin)))

(defun triage-inbox--pin-open (deck)
  "Split a pinned window off the bottom of the window DECK and return it.
Return nil when DECK is too small to split."
  (when-let* ((pin (let ((window-combination-limit t))
                     (ignore-errors (split-window deck nil 'below)))))
    (setq tab-bar-history-omit t)
    (set-window-parameter pin 'triage-pin deck)
    (pcase-dolist (`(,parameter . ,value) triage-inbox--pin-parameters)
      (set-window-parameter pin parameter value))
    (set-window-dedicated-p pin t)
    (set-window-cursor-type pin nil)
    pin))

(defun triage-inbox--pin-close (pin)
  "Delete the pinned window PIN.
Make it a plain window instead when it is the last one on its frame."
  (setq tab-bar-history-omit t)
  (if (eq (window-deletable-p pin) t)
      (delete-window pin)
    (set-window-parameter pin 'triage-pin nil)
    (pcase-dolist (`(,parameter . ,_) triage-inbox--pin-parameters)
      (set-window-parameter pin parameter nil))
    (set-window-dedicated-p pin nil)
    (set-window-cursor-type pin t)))

(defun triage-inbox--pin-fit (deck starts)
  "Pin the end of the card under the window DECK when the card is too tall.
STARTS are the places the pinned part may start, the earliest first.  The
pinned part takes at most two thirds of the height, so the card keeps room
to scroll."
  (let* ((pin (triage-inbox--pin-of deck))
         (room (+ (window-body-height deck t) (if pin (window-pixel-height pin) 0)))
         (height (lambda (from)
                   (cdr (window-text-pixel-size deck from (point-max)))))
         (tail (and (> (funcall height (point-min)) room)
                    (seq-find (lambda (start)
                                (<= (funcall height start) (/ (* room 2) 3)))
                              starts)))
         (window-min-height 1))
    (cond
     ((not tail) (when pin (triage-inbox--pin-close pin)))
     ((setq pin (or pin (triage-inbox--pin-open deck)))
      (let* ((delta (- (ceiling (funcall height tail)
                                (frame-char-height (window-frame pin)))
                       (window-total-height pin)))
             (overlay (make-overlay tail (point-max))))
        (unless (zerop delta)
          (setq tab-bar-history-omit t)
          (window-resize-no-error pin delta))
        ;; The pinned window starts at the pinned part, so the deck window
        ;; alone hides it.  An invisible overlay would move point in the
        ;; pinned window as well, where a click has to land on a button.
        (overlay-put overlay 'triage-pin t)
        (overlay-put overlay 'window deck)
        (overlay-put overlay 'display "")
        (set-window-point pin tail)
        (set-window-start pin tail))))))

(defun triage-inbox--pin-sync ()
  "Keep the actions of a tall card on screen in every window of the deck.
A pinned window under the deck window shows the Action section and the
dock, and the deck window scrolls the rest of the card above it."
  (remove-overlays nil nil 'triage-pin t)
  (let* ((windows (get-buffer-window-list nil nil t))
         (section (magit-get-section
                   `((triage-star . action) (triage-card . ,triage-inbox--shown-id)
                     (triage-inbox-root))))
         (start (and section (oref section start)))
         (starts (and start
                      (delq nil (list start
                                      (text-property-any start (point-max)
                                                         'triage-choices t)))))
         decks)
    (dolist (window windows)
      (let ((deck (window-parameter window 'triage-pin)))
        (cond
         ((not deck) (push window decks))
         ((not (and (memq deck windows) (eq (window-prev-sibling window) deck)))
          (triage-inbox--pin-close window)
          (when (window-live-p window)
            (push window decks))))))
    (dolist (deck decks)
      (triage-inbox--pin-fit deck starts))))

(defun triage-inbox--pin-later ()
  "Update the pinned windows once the window change under way is over."
  (unless triage-inbox--pin-timer
    (setq triage-inbox--pin-timer
          (run-at-time 0 nil
                       (lambda ()
                         (triage-inbox--with-deck
                           (setq triage-inbox--pin-timer nil)
                           (triage-inbox--pin-sync)))))))

(defun triage-inbox--pin-leave ()
  "Select the deck window for a key pressed in its pinned window.
A click on a pinned button selects the pinned window.  The window stays
selected while text is marked there, so a key can copy that text."
  (when-let* ((deck (window-parameter nil 'triage-pin))
              ((window-live-p deck))
              ((not (mouse-event-p last-command-event)))
              ((not (region-active-p))))
    (select-window deck)))

(defun triage-inbox--pin-quit ()
  "Close the pinned window of the selected window before it quits."
  (when-let* ((pin (triage-inbox--pin-of (selected-window))))
    (triage-inbox--pin-close pin)))

(defun triage-inbox-wheel (event &optional arg)
  "Scroll as `mwheel-scroll' does for EVENT and ARG.
A wheel turned over a pinned window scrolls the card above it."
  (interactive (list last-input-event current-prefix-arg))
  (let* ((position (event-start event))
         (deck (window-parameter (posn-window position) 'triage-pin)))
    ;; `mwheel-scroll' scrolls the window that the event names.
    (mwheel-scroll (if (window-live-p deck)
                       `(,(car event) (,deck ,@(cdr position)) ,@(cddr event))
                     event)
                   arg)))

(defun triage-inbox--resized (window)
  "Redraw the deck in WINDOW for a changed text width.
The size hook also runs when a window changes buffer, and the window
already shows the next buffer.  Drawing then would write the deck into
that buffer."
  (when (eq (window-buffer window) (current-buffer))
    (unless (eql triage-inbox--width (triage-render--width))
      (triage-inbox--render))))

(defun triage-inbox--rail (cards idx)
  "Return one bar per card in CARDS, the bar at IDX drawn as current.
A card's bar height comes from its priority, 1 tallest and 5 shortest."
  (apply #'concat
         (cl-loop for card in cards
                  for i from 0
                  collect (let ((level (max 1 (min 5 (or (alist-get 'priority card) 5)))))
                            (propertize (substring "█▆▄▂▁" (1- level) level)
                                        'font-lock-face
                                        (if (= i idx) 'triage-rail-current 'triage-rail))))))

(defun triage-inbox--header-line ()
  "Return the deck header: position, rail, age, counts and connection.
A header wider than the window drops the counts first.  The key hint
goes next and the age goes last."
  (let* ((cards triage-queue-cards)
         (count (length cards))
         (idx (max 0 (min triage-inbox--idx (1- count))))
         (filter (and triage-queue-status
                      (format "%s %d/%d" triage-queue-status count
                              (+ count (length triage-queue-hidden)))))
         (counts (format "ask %d · plan %d · finding %d · info %d"
                         (alist-get 'ask triage-queue-counts 0)
                         (alist-get 'plan triage-queue-counts 0)
                         (alist-get 'finding triage-queue-counts 0)
                         (alist-get 'info triage-queue-counts 0)))
         (connection (pcase triage-queue-connection
                       ('connected "Connected")
                       ('reconnecting "Reconnecting")
                       (_ "Connecting")))
         (waiting (and cards
                       (format "waiting %s"
                               (triage-card-age
                                (or (alist-get 'created_ms (nth idx cards)) 0)
                                (round (* 1000 (float-time)))))))
         (parts (if (null cards)
                    (list counts connection)
                  (cl-remove nil
                             (list (format "%d of %d" (1+ idx) count)
                                   filter
                                   (triage-inbox--rail cards idx)
                                   waiting counts connection "? keys"))))
         ;; The header starts at the text column and may run into the right margin.
         (room (+ (window-body-width) (or (cdr (window-margins)) 0))))
    (dolist (part (list counts "? keys" waiting))
      (when (> (string-width (string-join parts "   ")) room)
        (setq parts (delete part parts))))
    (string-join parts "   ")))

;;; Picking, steps and primary, ports of pick, pickStep and primary

(defun triage-inbox--go-step (card step)
  "Move the draft of CARD to STEP and redraw, as goStep does in app.js."
  (let* ((draft (triage-queue-draft card))
         (answers (triage-draft-answers draft))
         (answer (and answers (< step (length answers)) (aref answers step))))
    (setf (triage-draft-step draft) step
          (triage-draft-other draft) (or (alist-get 'text answer) ""))
    (triage-inbox--render)))

(defun triage-inbox--answer-step (card answer)
  "Store ANSWER for the current question of CARD and advance.
ANSWER is `((option . I))', `((text . S))', or `((options . VECTOR))' with
an optional text for a multi-select question.  The next unanswered
question comes next, else the review step, as answerStep does."
  (let* ((draft (triage-queue-draft card))
         (count (length (alist-get 'questions card)))
         (step (triage-draft-step draft))
         (answers (or (triage-draft-answers draft)
                      (setf (triage-draft-answers draft) (make-vector count nil)))))
    (aset answers step answer)
    (triage-inbox--go-step
     card
     (or (cl-loop for i from (1+ step) below count
                  when (null (aref answers i)) return i)
         count))))

(defun triage-inbox--answer-checked (card)
  "Answer CARD's multi-select question with its ticked rows and Other text."
  (let* ((draft (triage-queue-draft card))
         (text (string-trim (triage-draft-other draft))))
    (triage-inbox--answer-step
     card
     `((options . ,(vconcat (triage-queue-checked card (triage-draft-step draft))))
       ,@(unless (string-empty-p text) `((text . ,text)))))))

(defun triage-inbox--record-text (draft option)
  "Return the Your text of DRAFT for the record-only OPTION, or :null when empty.
OPTION's `needs' names the input it reads, \"text\" or \"text_or_note\".
When that input is blank, ask for the text, as app.js refuses the choice.
Signal a `user-error' when the text stays blank."
  (let ((needs (alist-get 'needs option))
        (typed (or (triage-draft-other draft) "")))
    (when (and (member needs '("text" "text_or_note"))
               (string-empty-p (string-trim typed))
               (or (equal needs "text")
                   (string-empty-p (string-trim (triage-draft-note draft)))))
      (setq typed (read-string "Your text: "))
      (setf (triage-draft-other draft) typed)
      (when (string-empty-p (string-trim typed))
        (user-error "Type in Your text%s before choosing %s"
                    (if (equal needs "text") "" " or the note")
                    (alist-get 'label option))))
    (triage-inbox--or-null typed)))

(defun triage-inbox--other (card)
  "Ask for Other text on CARD and answer with it.
A multi-select question adds the text to its ticked rows, and blank text
removes it.  Elsewhere signal a `user-error' when the text is blank."
  (let* ((draft (triage-queue-draft card))
         (questions (alist-get 'questions card))
         (multi (alist-get 'multi (nth (triage-draft-step draft) questions)))
         (typed (read-string "Your answer: " (triage-draft-other draft)))
         (text (string-trim typed)))
    (when (and (string-empty-p text) (not multi))
      (user-error "Type an answer first"))
    (setf (triage-draft-other draft) typed)
    (cond
     (multi (triage-inbox--answer-checked card))
     (questions (triage-inbox--answer-step card `((text . ,text))))
     (t
      (triage-inbox--act
       card "answer"
       `((option . :null)
         (text . ,(if (triage-card-record-only-p card) typed text))
         (note . ,(triage-inbox--note-value draft))))))))

(defun triage-inbox--pick-step (card i)
  "Handle digit index I on a question step of CARD.
On a multi-select question a digit ticks or unticks its row.
Signal a `user-error' when I names no option and not Other."
  (let* ((draft (triage-queue-draft card))
         (step (triage-draft-step draft))
         (questions (alist-get 'questions card))
         (question (nth step questions)))
    (if (null question)
        (if (< i (length questions))
            (triage-inbox--go-step card i)
          (user-error "No option %d" (1+ i)))
      (let ((options (alist-get 'options question)))
        (cond
         ((and (alist-get 'multi question) (< i (length options)))
          (triage-queue-toggle-checked card step i)
          (triage-inbox--render))
         ((< i (length options))
          (triage-inbox--answer-step card (list (cons 'option i))))
         ((and (= i (length options)) (triage-card-other-allowed-p card step))
          (triage-inbox--other card))
         (t (user-error "No option %d" (1+ i))))))))

(defun triage-inbox--refinement (draft)
  "Return the trimmed Other text of DRAFT, asking for it when blank.
Signal a `user-error' when the prompt is left empty too."
  (let ((text (string-trim (triage-draft-other draft))))
    (when (string-empty-p text)
      (setf (triage-draft-other draft)
            (read-string "Refinement: " (triage-draft-other draft)))
      (setq text (string-trim (triage-draft-other draft)))
      (when (string-empty-p text)
        (user-error "Add refinement text in Other before choosing Refine")))
    text))

(defun triage-inbox--answer-option (card option i)
  "Answer CARD with OPTION, the option at index I, as pick does in app.js.
A record-only finding posts the answer with its text, and with the saved
edit when OPTION carries a draft.  Any other finding opens the dispatch
sheet.  A plan Refine needs Other text, and a plan Approve adds the
execution model."
  (let ((kind (alist-get 'kind card))
        (label (alist-get 'label option))
        (draft (triage-queue-draft card)))
    (cond
     ((triage-card-record-only-p card)
      (let ((edit (and (alist-get 'draft option) (triage-draft-edit draft))))
        (triage-inbox--act card "answer"
                           `((option . ,i)
                             (text . ,(triage-inbox--record-text draft option))
                             (note . ,(triage-inbox--note-value draft))
                             ,@(and edit `((draft . ,edit)))))))
     ((equal kind "finding")
      (triage-launch-dispatch card nil (triage-card-option-task option) :option i))
     (t
      (let* ((refine (and (equal kind "plan") (equal label "Refine")))
             (text (and refine (triage-inbox--refinement draft)))
             (body `((option . ,i)
                     (text . ,(or text :null))
                     (note . ,(triage-inbox--note-value draft)))))
        (when (and (equal kind "plan") (equal label "Approve"))
          (setq body
                (append body
                        `((executor . ,(triage-inbox--or-null (triage-draft-executor draft)))
                          (executor_thinking
                           . ,(triage-inbox--or-null (triage-draft-executor-thinking draft)))))))
        (triage-inbox--act card "answer" body))))))

(defun triage-inbox--pick (card i)
  "Handle the digit index I on CARD, as pick does in app.js.
Do nothing while the guard runs.  Otherwise explain any digit that
does nothing."
  (unless (triage-inbox--guarded-p)
    (let ((step (triage-inbox--step card))
          (options (alist-get 'options card)))
      (cond
       ((alist-get 'questions card)
        (triage-inbox--pick-step card i))
       ((and (= i (length options)) (triage-card-other-allowed-p card step))
        (triage-inbox--other card))
       ((triage-card-choice-p card)
        (if (nth i options)
            (triage-inbox--act card "answer" `((option . ,i) (text . :null) (note . :null)))
          (user-error "No option %d" (1+ i))))
       ((equal (alist-get 'kind card) "info") nil)
       ((null (nth i options)) (user-error "No option %d" (1+ i)))
       (t (triage-inbox--answer-option card (nth i options) i))))))
(defun triage-inbox--send-answers (card)
  "Send every stored answer for CARD, or say which are missing."
  (let* ((draft (triage-queue-draft card))
         (answers (triage-draft-answers draft)))
    (when (or (null answers) (cl-some #'null answers))
      (user-error "Answer every question first"))
    (if (equal (alist-get 'kind card) "finding")
        (triage-launch-dispatch card nil "act" :answers answers)
      (triage-inbox--act card "answer"
                         `((answers . ,answers)
                           (note . ,(triage-inbox--note-value draft)))))))

(defun triage-inbox--primary-step (card)
  "Run the primary action of CARD's current question step, as app.js does."
  (let* ((step (triage-inbox--step card))
         (question (nth step (alist-get 'questions card))))
    (cond
     ((null question) (triage-inbox--send-answers card))
     ((not (alist-get 'multi question))
      (triage-inbox--pick card (triage-card-rec-index (alist-get 'options question))))
     ((not (triage-inbox--guarded-p)) (triage-inbox--answer-checked card)))))

(defun triage-inbox--list-members (card)
  "Return the deck cards that share CARD's list key."
  (let ((key (triage-card-list-key card)))
    (when key
      (cl-remove-if-not (lambda (other) (equal (triage-card-list-key other) key))
                        triage-queue-cards))))

(defun triage-inbox--show-id (id)
  "Show the deck card with ID."
  (let ((pos (cl-position id triage-queue-cards
                          :key (lambda (card) (alist-get 'id card)) :test #'equal)))
    (unless pos (user-error "That card is not on show"))
    (setq triage-inbox--idx pos)
    (triage-inbox--render)))

(defun triage-inbox-acknowledge-list ()
  "Acknowledge every card in the shown card's priority 5 list."
  (interactive)
  (let* ((card (triage-inbox--card))
         (members (triage-inbox--list-members card)))
    (unless (and (eql (alist-get 'priority card) 5) (>= (length members) 2))
      (user-error "No list to acknowledge"))
    (triage-queue-close-cards members)))

(defun triage-inbox-remind ()
  "Set a reminder for a pending check on the shown card."
  (interactive)
  (let* ((card (triage-inbox--card 'remind))
         (checks (alist-get 'checks card))
         (check (if (> (length checks) 1)
                    (let* ((texts (cons "All checks"
                                        (cl-loop for text in checks for i from 0
                                                 collect (format "%d: %s" (1+ i) text))))
                           (choice (completing-read "Check: " texts nil t))
                           (index (cl-position choice texts :test #'equal)))
                      (if (zerop index) :null (1- index)))
                  0))
         (times '(("Tomorrow" . 1440) ("In 3 days" . 4320) ("In a week" . 10080)))
         (when-label (completing-read "Bring it back (card stays): " (mapcar #'car times) nil t)))
    (triage-queue-remind card check (alist-get when-label times nil nil #'equal))))

(defun triage-inbox--primary (card)
  "Run CARD's lead, else the step action or recommended option."
  (when (not (triage-card-choice-p card))
    (let ((lead (triage-card-lead card (triage-inbox--step card))))
      (cond
       (lead (funcall (triage-inbox--command lead)))
       ((alist-get 'questions card)
        (triage-inbox--primary-step card))
       (t (triage-inbox--pick card (triage-card-rec-index (alist-get 'options card))))))))

;;; Draft editor

(defvar-local triage-edit--card nil
  "Id of the card whose draft this edit buffer holds.")

(defvar-keymap triage-edit-mode-map
  :doc "Keymap for `triage-edit-mode'."
  "<remap> <save-buffer>" #'triage-edit-save
  "C-c C-c" #'triage-edit-finish
  "C-c C-k" #'triage-edit-cancel)

(define-derived-mode triage-edit-mode text-mode "Triage Edit"
  "Edit a card's draft the way an external editor would.
\\[triage-edit-save] saves the text into the card.
\\[triage-edit-finish] saves it and closes the buffer.
\\[triage-edit-cancel] closes the buffer without saving.
Lines stay as typed, because the draft goes out without hard wraps."
  :after-hook (auto-fill-mode -1)
  (visual-line-mode 1)
  (setq-local header-line-format
              (substitute-command-keys
               (concat "\\<triage-edit-mode-map>"
                       "\\[triage-edit-finish] save to the card and close   "
                       "\\[triage-edit-save] save   \\[triage-edit-cancel] cancel"))))

(defun triage-inbox--edit-buffer (id)
  "Return the live edit buffer of the card with ID, or nil."
  (cl-find-if (lambda (buffer)
                (equal (buffer-local-value 'triage-edit--card buffer) id))
              (buffer-list)))

(defun triage-inbox--edit-draft (card index)
  "Open the draft of CARD's option at INDEX in an edit buffer.
The text starts from the edit saved into CARD, else from the option's
draft.  An edit buffer already open for CARD comes back as it was."
  (let ((id (alist-get 'id card)))
    (pop-to-buffer
     (or (triage-inbox--edit-buffer id)
         (with-current-buffer (generate-new-buffer
                               (format "*triage edit: %s*" (triage-card-title-of card)))
           (triage-edit-mode)
           (setq triage-edit--card id)
           (insert (or (triage-draft-edit (triage-queue-draft card))
                       (alist-get 'draft (nth index (alist-get 'options card)))))
           (set-buffer-modified-p nil)
           (goto-char (point-min))
           (current-buffer))))))

(defun triage-inbox--draft-offered-p ()
  "Return non-nil when the shown card has a draft to edit."
  (when-let* ((buf (get-buffer "*triage*")))
    (with-current-buffer buf
      (and triage-inbox--shown-card
           (triage-card-draft-index triage-inbox--shown-card)
           t))))

(defun triage-inbox-edit-draft ()
  "Edit the shown card's draft in its own buffer."
  (interactive)
  (let* ((card (triage-inbox--card))
         (index (triage-card-draft-index card)))
    (unless index
      (user-error "This card has no draft to edit"))
    (triage-inbox--edit-draft card index)))

(defun triage-edit-save ()
  "Save the buffer text into its card, whose draft option then sends it.
A blank buffer clears the edit, and the option sends its own draft again."
  (interactive)
  (let* ((id triage-edit--card)
         (card (triage-queue-find id))
         (text (string-trim (buffer-substring-no-properties (point-min) (point-max)))))
    (unless card
      (user-error "This card left the queue, so the edit stays in this buffer"))
    (setf (triage-draft-edit (triage-queue-draft card))
          (and (not (string-empty-p text)) text))
    (set-buffer-modified-p nil)
    (triage-inbox--with-deck (triage-inbox--render))
    (message "Saved into the card")))

(defun triage-edit--close ()
  "Kill the edit buffer and give its window back."
  (if-let* ((window (get-buffer-window (current-buffer))))
      (quit-window t window)
    (kill-buffer)))

(defun triage-edit-finish ()
  "Save the buffer text into its card and close the buffer."
  (interactive)
  (triage-edit-save)
  (triage-edit--close))

(defun triage-edit-cancel ()
  "Close the buffer and drop the edits made since the last save."
  (interactive)
  (when (or (not (buffer-modified-p))
            (yes-or-no-p "Drop the changes made since the last save? "))
    (set-buffer-modified-p nil)
    (triage-edit--close)))

;;; Commands

(defun triage-inbox-next ()
  "Show the next card in the deck."
  (interactive)
  (triage-inbox--move 1))

(defun triage-inbox-previous ()
  "Show the previous card in the deck."
  (interactive)
  (triage-inbox--move -1))

(defun triage-inbox--move (delta)
  "Move the shown card by DELTA positions, clamped to the deck, and redraw."
  (setq triage-inbox--idx
        (max 0 (min (+ triage-inbox--idx delta) (1- (length triage-queue-cards)))))
  (triage-inbox--render))

(defun triage-inbox-pick ()
  "Pick the option whose digit key was just pressed."
  (interactive)
  (triage-inbox--pick (triage-inbox--card) (- last-command-event ?1)))

(defun triage-inbox-primary ()
  "Run the shown card's primary action, which Enter triggers."
  (interactive)
  (let ((id (get-text-property (point) 'triage-list-id)))
    (cond (id (triage-inbox--show-id id))
          ((triage-inbox--guarded-p))
          (t (triage-inbox--primary (triage-inbox--card))))))

(defun triage-inbox-plan ()
  "Open the plan sheet, with the Act task, for the shown card."
  (interactive)
  (let ((card (triage-inbox--card 'plan)))
    (triage-launch-dispatch card "plan" "act")))

(defun triage-inbox-dispatch-new ()
  "Open the Dispatch sheet with Investigate on the engine's default mode.
The sheet starts a fresh session for the card."
  (interactive)
  (triage-launch-dispatch (triage-inbox--card 'dispatch-new) nil "investigate"))

(defun triage-inbox--read-prompt-model (card current)
  "Read the model to move CARD's session to before its next prompt.
CURRENT is the selector it runs on now, or nil.  Return nil to keep it."
  (let* ((catalog (triage-api-request-sync
                   'get (format "/v1/models?engine=%s"
                                (or (alist-get 'engine card) "omp"))))
         (name (and current (triage-launch--model-fallback catalog current))))
    (triage-launch--read-quick-model
     (if name (format "Current (%s)" name) "Current")
     (cons (cons 'default current) catalog))))

(defun triage-inbox-next-prompt (&optional switch)
  "Send one more turn to the shown card's own session.
The prompt names the model the session runs on.  With prefix argument
SWITCH, pick another model first; the session moves to it before it
takes the text."
  (interactive "P")
  (let* ((card (triage-inbox--card 'next-prompt))
         (current (condition-case nil
                      (alist-get 'model
                                 (triage-api-request-sync
                                  'get (triage-api-card-path (alist-get 'id card) "model")
                                  :timeout 5))
                    (triage-api-error nil)))
         (model (and switch (triage-inbox--read-prompt-model card current)))
         (text (read-string (format "Next prompt (%s): "
                                    (or model current "model unknown")))))
    (when (string-blank-p text)
      (user-error "Type what the session should do next"))
    (triage-inbox--act card "next-prompt"
                       (if model
                           `((text . ,text) (model . ,model))
                         `((text . ,text))))))

(defun triage-inbox-fix ()
  "Open the Dispatch sheet with Fix on the engine's default mode."
  (interactive)
  (triage-launch-dispatch (triage-inbox--card 'fix) nil "fix"))

(defun triage-inbox-act ()
  "Open the Dispatch sheet with Act on the engine's default mode."
  (interactive)
  (triage-launch-dispatch (triage-inbox--card 'act) nil "act"))

(defun triage-inbox-quick ()
  "Run the shown card's one-click suggestion, as its dock row describes."
  (interactive)
  (let* ((card (triage-inbox--card 'quick))
         (quick (triage-card-quick card)))
    (unless quick (user-error "No quick action on this card"))
    (if-let* ((pick (plist-get quick :pick)))
        (triage-inbox--pick card pick)
      (triage-inbox--act card (plist-get quick :verb) (plist-get quick :body)))))

(defun triage-inbox-plan-into ()
  "Open the Plan into sheet with Act for the shown card."
  (interactive)
  (triage-launch-dispatch (triage-inbox--card 'plan-into) "plan-into" "act"))

(defun triage-inbox-do-next ()
  "Open the Goal sheet with Act to carry out the next step."
  (interactive)
  (triage-launch-dispatch (triage-inbox--card 'do-next) "goal" "act"))

(defun triage-inbox-close ()
  "Acknowledge the shown card and close its pane session."
  (interactive)
  (let ((card (triage-inbox--card 'close)))
    (triage-inbox--act card "close"
                       `((note . ,(triage-inbox--note-value (triage-queue-draft card)))))))

(defun triage-inbox-acknowledge ()
  "Acknowledge the shown info card."
  (interactive)
  (let ((card (triage-inbox--card 'ack)))
    (triage-inbox--act card "answer"
                       `((option . :null) (text . :null)
                         (note . ,(triage-inbox--note-value (triage-queue-draft card)))))))

(defun triage-inbox-request-report ()
  "Ask the shown card's pane session for its final report."
  (interactive)
  (triage-inbox--act (triage-inbox--card 'request) "report" nil))

(defun triage-inbox-restore ()
  "Restore the run behind the shown card."
  (interactive)
  (triage-inbox--act (triage-inbox--card 'restore) "restore" nil))

(defun triage-inbox-open-cli ()
  "Open the ompsdk or dsh session behind the shown card in a window of its own."
  (interactive)
  (triage-inbox--act (triage-inbox--card 'cli) "cli" nil))

(defun triage-inbox-skip ()
  "Skip the shown card."
  (interactive)
  (triage-inbox--act (triage-inbox--card 'skip) "skip" nil))

(defun triage-inbox-later ()
  "Defer the shown card for 25 minutes."
  (interactive)
  (triage-inbox--act (triage-inbox--card 'later) "later" '((minutes . 25))))

(defun triage-inbox-note ()
  "Edit the draft note of the shown card."
  (interactive)
  (let* ((card (triage-inbox--card 'note))
         (draft (triage-queue-draft card)))
    (setf (triage-draft-note draft) (read-string "Note: " (triage-draft-note draft)))
    (triage-inbox--render)))

(defun triage-inbox-other ()
  "Answer the shown card with text typed into Other."
  (interactive)
  (triage-inbox--other (triage-inbox--card 'other)))

(defun triage-inbox-copy ()
  "Copy the body of the shown info card to the kill ring."
  (interactive)
  (kill-new (alist-get 'body (triage-inbox--card 'copy)))
  (message "Reply copied."))

(defun triage-inbox-executor ()
  "Choose the execution model for the shown plan card.
The choices come from the engine's catalog."
  (interactive)
  (let* ((card (triage-inbox--card 'executor))
         (id (alist-get 'id card))
         (draft (triage-queue-draft card))
         (engine (or (alist-get 'engine card) "omp")))
    (triage-launch--with-catalog
     engine
     (lambda (catalog)
       (when (equal id (alist-get 'id triage-inbox--shown-card))
         (let* ((models (alist-get 'execution_models catalog))
                (executor (alist-get 'default_executor catalog))
                (model (triage-launch--find-model catalog executor))
                (default (triage-launch--default-label
                          (cond (model (alist-get 'name model))
                                (executor executor)
                                (t "omp smol role"))))
                (names (mapcar (lambda (model)
                                 (cons (alist-get 'selector model) (alist-get 'name model)))
                               models))
                (completion-extra-properties
                 (list :annotation-function
                       (lambda (selector)
                         (when-let* ((name (cdr (assoc selector names))))
                           (concat "  " name)))))
                (choice (completing-read "Execution model: " (cons default (mapcar #'car names))
                                         nil t nil nil default))
                (selector (if (equal choice default) "" choice)))
           (setf (triage-draft-executor draft) selector)
           (triage-inbox--render)))))))

(defun triage-inbox-peek ()
  "Open a live peek of the shown card's pane."
  (interactive)
  (triage-peek-open (triage-inbox--card 'peek)))

(defun triage-inbox--view-file (card index)
  "Show file INDEX of CARD read-only.
A file this machine can read opens in another window with file-local
variables off.  Any other file opens the card in the web inbox, which
previews it from the daemon."
  (let ((path (nth index (alist-get 'files card))))
    (if (and path (file-regular-p path) (file-readable-p path))
        (let ((enable-local-variables nil)
              (enable-local-eval nil))
          (find-file-read-only-other-window path))
      (browse-url (concat (triage-api-url "/") "#card="
                          (url-hexify-string (alist-get 'id card)))))))

(defun triage-inbox-view-file (index)
  "View file INDEX of the shown card.  With several files, ask which."
  (interactive
   (let ((files (alist-get 'files (triage-inbox--card 'files))))
     (list (if (cdr files)
               (cl-position (completing-read "File: " files nil t) files :test #'equal)
             0))))
  (triage-inbox--view-file (triage-inbox--card 'files) index))

(defun triage-inbox-context ()
  "Open the recap of the shown card's session."
  (interactive)
  (triage-context-open (alist-get 'id (triage-inbox--card 'context))))

(defun triage-inbox-jump ()
  "Jump to the shown card's pane."
  (interactive)
  (let* ((card (triage-inbox--card 'jump))
         (pane (triage-card-pane card))
         (target (alist-get 'target (alist-get 'source card))))
    (triage-api-request
     'post (triage-api-session-path pane "jump")
     :then (lambda (_body) (message "Jumped to %s" (or target pane)))
     :else (lambda (_status text)
             (message "%s" (propertize text 'face 'error))))))

(defun triage-inbox-close-finished ()
  "Close the finished cards on show, one request at a time."
  (interactive)
  (if (triage-queue-finished)
      (triage-queue-close-finished)
    (user-error "No finished cards on show")))

(defun triage-inbox-filter (status)
  "Show only the cards with STATUS, a label present in the queue.
With no STATUS, show every card."
  (interactive
   (let ((cards (append triage-queue-cards triage-queue-hidden)))
     (unless cards
       (user-error "No cards to filter"))
     (let ((counts (make-hash-table :test #'equal)))
       (dolist (card cards)
         (let ((label (plist-get (triage-card-status card) :label)))
           (puthash label (1+ (gethash label counts 0)) counts)))
       (let* ((labels (hash-table-keys counts))
              (completion-extra-properties
               (list :annotation-function
                     (lambda (label)
                       (unless (equal label "All statuses")
                         (format " (%d)" (gethash label counts 0))))))
              (choice (completing-read "Status: " (cons "All statuses" labels) nil t)))
         (list (unless (equal choice "All statuses") choice))))))
  (triage-queue--filter status)
  (run-hooks 'triage-queue-update-hook))

(defun triage-inbox-refresh ()
  "Retry the queue stream now and refresh the deck."
  (interactive)
  (setq triage-queue--retry-delay 1)
  (triage-queue--reconnect))

;;; Menu

(transient-define-prefix triage-inbox-menu ()
  "Every key a triage card answers to, grouped by what it does."
  [["Answer"
    (:info "1-9 pick an option · RET primary")
    ("o" "Other" triage-inbox-other
     :inapt-if-not (lambda () (triage-inbox--offers-p 'other)))
    ("a" "Acknowledge" triage-inbox-acknowledge
     :inapt-if-not (lambda () (triage-inbox--offers-p 'ack)))
    ("C" "Acknowledge & close" triage-inbox-close
     :inapt-if-not (lambda () (triage-inbox--offers-p 'close)))
    ("s" "Skip" triage-inbox-skip
     :inapt-if-not (lambda () (triage-inbox--offers-p 'skip)))
   ("l" "Later" triage-inbox-later
    :inapt-if-not (lambda () (triage-inbox--offers-p 'later)))
   ("M" "Remind me" triage-inbox-remind
    :inapt-if-not (lambda () (triage-inbox--offers-p 'remind)))
   ("G" "Acknowledge list" triage-inbox-acknowledge-list
    :inapt-if-not (lambda ()
                    (and triage-inbox--shown-card
                         (eql (alist-get 'priority triage-inbox--shown-card) 5)
                         (>= (length (triage-inbox--list-members triage-inbox--shown-card)) 2))))
    ("n" "Note" triage-inbox-note
     :inapt-if-not (lambda () (triage-inbox--offers-p 'note)))
    ("E" "Edit draft" triage-inbox-edit-draft
     :inapt-if-not triage-inbox--draft-offered-p)
    ("w" "Copy reply" triage-inbox-copy
     :inapt-if-not (lambda () (triage-inbox--offers-p 'copy)))
    ("e" "Execution model" triage-inbox-executor
     :inapt-if-not (lambda () (triage-inbox--offers-p 'executor)))]
   ["Launch"
    ("d" "Dispatch new session" triage-inbox-dispatch-new
     :inapt-if-not (lambda () (triage-inbox--offers-p 'dispatch-new)))
    ("m" "Send next prompt" triage-inbox-next-prompt
     :inapt-if-not (lambda () (triage-inbox--offers-p 'next-prompt)))
    ("f" "Fix" triage-inbox-fix
     :inapt-if-not (lambda () (triage-inbox--offers-p 'fix)))
    ("A" "Act" triage-inbox-act
     :inapt-if-not (lambda () (triage-inbox--offers-p 'act)))
    ("P" "Plan into" triage-inbox-plan-into
     :inapt-if-not (lambda () (triage-inbox--offers-p 'plan-into)))
    ("p" "Plan" triage-inbox-plan
     :inapt-if-not (lambda () (triage-inbox--offers-p 'plan)))
    ("D" "Do next step" triage-inbox-do-next
     :inapt-if-not (lambda () (triage-inbox--offers-p 'do-next)))]
   ["Session"
    ("v" "Peek" triage-inbox-peek
     :inapt-if-not (lambda () (triage-inbox--offers-p 'peek)))
    ("V" "View file" triage-inbox-view-file
     :inapt-if-not (lambda () (triage-inbox--offers-p 'files)))
    ("t" "Context" triage-inbox-context
     :inapt-if-not (lambda () (triage-inbox--offers-p 'context)))
    ("J" "Jump" triage-inbox-jump
     :inapt-if-not (lambda () (triage-inbox--offers-p 'jump)))
    ("r" "Request final report" triage-inbox-request-report
     :inapt-if-not (lambda () (triage-inbox--offers-p 'request)))
    ("R" "Restore run" triage-inbox-restore
     :inapt-if-not (lambda () (triage-inbox--offers-p 'restore)))
    ("O" "Open in CLI" triage-inbox-open-cli
     :inapt-if-not (lambda () (triage-inbox--offers-p 'cli)))]
  ["Inbox"
   ("j" "Next card" triage-inbox-next)
   ("k" "Previous card" triage-inbox-previous)
   ("g" "Refresh" triage-inbox-refresh)
   ("h" "History" triage-history)
   ("F" "Filter by status" triage-inbox-filter
    :inapt-if-not (lambda () triage-queue-cards))
   ("Z" "Close finished cards" triage-inbox-close-finished
    :inapt-if-not (lambda () (triage-queue-finished)))
   ("c" "New session" triage-new-session)
   ("q" "Quit" quit-window)]])

(provide 'triage-inbox)
;;; triage-inbox.el ends here
