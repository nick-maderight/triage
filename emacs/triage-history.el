;;; triage-history.el --- Handled-card history and context for triage -*- lexical-binding: t; -*-

;;; Commentary:

;; The history table lists cards handled recently.  The context view shows
;; the thread around one card.  Both read the swipe records the daemon keeps.

;;; Code:

(require 'cl-lib)
(require 'magit-section)
(require 'tabulated-list)
(require 'triage-api)
(require 'triage-card)
(require 'triage-queue)
(require 'triage-render)

(defun triage-history--midnight-ms (days)
  "Return local midnight DAYS after today, in epoch milliseconds."
  (let* ((now (decode-time))
         (midnight (encode-time
                    (list 0 0 0 (+ (decoded-time-day now) days)
                          (decoded-time-month now) (decoded-time-year now)
                          nil -1 nil))))
    (truncate (* 1000 (float-time midnight)))))

(defun triage-history-fetch (then else &optional before)
  "Fetch the recent history and call THEN with the decoded body.
ELSE receives the failure as (STATUS MESSAGE), as `triage-api-request'
does.  The body holds `cards' and `today_count'.  BEFORE, when given, is
the cursor for older entries."
  (triage-api-request
   'get
   (concat "/v1/history?limit=50&today_start_ms=" (number-to-string (triage-history--midnight-ms 0))
           "&today_end_ms=" (number-to-string (triage-history--midnight-ms 1))
           (if before (concat "&before=" (number-to-string before)) ""))
   :then then
   :else else))
(defun triage-history--tone-face (tone)
  "Return the face for status TONE."
  (pcase tone
    ('positive 'triage-status-positive)
    ('warning 'triage-status-warning)
    ('negative 'triage-status-negative)
    (_ 'triage-status-neutral)))

(defun triage-history--title (card)
  "Return the title of CARD, or `Untitled card' when it has none."
  (let ((title (alist-get 'title card)))
    (if (and (stringp title) (not (string-empty-p title)))
        title
      "Untitled card")))

(defun triage-history--entry (row now)
  "Return the table entry for history ROW as of NOW."
  (let* ((card (alist-get 'card row))
         (swipe (alist-get 'swipe row))
         (at (alist-get 'at_ms swipe))
         (status (triage-card-status card))
         (details (triage-card-swipe-details card swipe)))
    (list row
          (vector
           (if at (triage-card-clock at now) "Time unknown")
           (or (alist-get 'kind card) "unknown")
           (propertize (plist-get status :label)
                       'font-lock-face
                       (triage-history--tone-face (plist-get status :tone)))
           (triage-card-source-name (alist-get 'source card))
           (triage-history--title card)
           (concat (triage-card-swipe-status swipe "unknown")
                   (if (and details (not (string-empty-p details)))
                       (concat " · " details)
                     ""))))))

(defvar-local triage-history--next-before nil
  "Cursor for the next older page, or nil when none.")

(defvar-local triage-history--today nil
  "Count of cards handled today, or nil until the first load.")
(defvar-keymap triage-history-mode-map
  :parent tabulated-list-mode-map
  "RET" #'triage-history-visit
  "t" #'triage-history-context
  "r" #'triage-history-reload
  "g" #'triage-history-refresh
  "+" #'triage-history-older
  "q" #'quit-window)

(define-derived-mode triage-history-mode tabulated-list-mode "Triage-History"
  "Major mode that lists cards handled recently."
  (setq tabulated-list-format
        (vconcat (mapcar (lambda (column)
                           (list (car column) (cdr column) nil :pad-right 2))
                         '(("Time" . 9) ("Kind" . 7) ("Status" . 30) ("Source" . 16)
                           ("Title" . 40) ("Result" . 0))))
        tabulated-list-use-header-line nil
        truncate-lines t)
  (setq-local header-line-format '(:eval (triage-history--header-line))))

(defun triage-history--header-line ()
  "Return the header line of the history buffer."
  (format "History   Handled today: %s   %s   RET context   r reload   g refresh   q quit"
          (or triage-history--today "…")
          (if triage-history--next-before "+ older" "")))

(defun triage-history--show-text (buffer text)
  "Replace the contents of history BUFFER with TEXT, when BUFFER is live."
  (when (buffer-live-p buffer)
    (with-current-buffer buffer
      (let ((inhibit-read-only t))
        (erase-buffer)
        (insert text "\n")
        (goto-char (point-min))))))

(defun triage-history--show-body (buffer body &optional older)
  "Show the history BODY in BUFFER: the handled rows, newest first.
When OLDER is non-nil, append the rows to the existing list."
  (when (buffer-live-p buffer)
    (with-current-buffer buffer
      (let* ((inhibit-read-only t)
             (rows (alist-get 'cards body))
             (now (float-time))
             (next (alist-get 'next_before body)))
        (setq triage-history--today (alist-get 'today_count body))
        (setq triage-history--next-before next)
        (if older
            (when rows
              (setq tabulated-list-entries
                    (append tabulated-list-entries
                            (mapcar (lambda (row) (triage-history--entry row now)) rows)))
              (tabulated-list-init-header)
              (tabulated-list-print t))
          (erase-buffer)
          (if rows
              (progn
                (setq tabulated-list-entries
                      (mapcar (lambda (row) (triage-history--entry row now)) rows))
                (tabulated-list-init-header)
                (tabulated-list-print))
            (insert "No handled cards in recent history.\n"))
          (goto-char (point-min)))))))

(defun triage-history--load (buffer)
  "Fetch the history into BUFFER and show it there."
  (triage-history--show-text buffer "Loading history…")
  (triage-history-fetch
   (lambda (body) (triage-history--show-body buffer body))
   (lambda (_status msg)
     (triage-history--show-text
      buffer (format "History could not be loaded: %s" msg)))))

(defun triage-history-older ()
  "Load the next older page of history."
  (interactive)
  (when (null triage-history--next-before)
    (user-error "No older history"))
  (let ((buffer (current-buffer))
        (cursor triage-history--next-before))
    (setq triage-history--next-before nil)
    (triage-history-fetch
     (lambda (body) (triage-history--show-body buffer body t))
     (lambda (_status msg)
       (when (buffer-live-p buffer)
         (with-current-buffer buffer
           (setq triage-history--next-before cursor)))
       (message "History could not be loaded: %s" msg))
     cursor)))

(defun triage-history--current ()
  "Return the history row at point, refusing a deferred card."
  (let ((row (or (tabulated-list-get-id)
                 (user-error "No history row at point"))))
    (when (equal (alist-get 'action (alist-get 'swipe row)) "later")
      (user-error "A deferred card returns by itself"))
    row))

(defun triage-history-visit ()
  "Open the context thread of the row at point."
  (interactive)
  (triage-history-context))

(defun triage-history-context ()
  "Open the context thread of the card on the current row."
  (interactive)
  (triage-context-open
   (alist-get 'id (alist-get 'card (triage-history--current)))))

(defun triage-history-reload ()
  "Put the card on the current row back into the queue.
Refuse a record-only request, which its producer re-raises."
  (interactive)
  (let* ((card (alist-get 'card (triage-history--current)))
         (name (triage-history--title card))
         (buffer (current-buffer)))
    (when (alist-get 'record_only card)
      (user-error "Record-only requests are re-raised by their producer"))
    (triage-api-request
     'post (triage-api-card-path (alist-get 'id card) "reload")
     :then (lambda (_)
             (message "Reloaded · %s" name)
             (triage-queue-refresh)
             (triage-history--load buffer))
     :else (lambda (status msg)
             (if (and (eql status 409) (equal msg "card is already queued"))
                 (message "Already queued · %s" name)
               (message "%s"
                        (propertize (format "Reload failed: %s" msg)
                                    'face 'error)))))))

(defun triage-history-refresh ()
  "Fetch the history again."
  (interactive)
  (triage-history--load (current-buffer)))

;;;###autoload
(defun triage-history ()
  "Show the cards handled today and in recent history."
  (interactive)
  (let ((buffer (get-buffer-create "*triage history*")))
    (with-current-buffer buffer
      (unless (derived-mode-p 'triage-history-mode)
        (triage-history-mode)))
    (pop-to-buffer buffer)
    (triage-history--load buffer)))

(defvar-local triage-context--id nil
  "Id of the card whose thread this buffer shows.")

(defvar-local triage-context--token 0
  "Count of loads, so an answer to an earlier load is ignored.")

(defvar-keymap triage-context-mode-map
  :parent magit-section-mode-map
  "g" #'triage-context-refresh
  "q" #'quit-window)

(define-derived-mode triage-context-mode magit-section-mode "Triage-Context"
  "Major mode that shows the thread of cards around one card."
  (triage-render-setup-view))

(defun triage-context--show-text (buffer text)
  "Replace the contents of context BUFFER with TEXT."
  (with-current-buffer buffer
    (let ((inhibit-read-only t))
      (erase-buffer)
      (magit-insert-section (triage-context-root)
        (insert text "\n"))
      (goto-char (point-min)))))

(defun triage-context--show-body (buffer body)
  "Show the context BODY in BUFFER and point at the anchor card."
  (with-current-buffer buffer
    (let ((inhibit-read-only t)
          (items (alist-get 'items body))
          (anchor (alist-get 'anchor body))
          (truncated (alist-get 'truncated body))
          (anchor-at nil)
          (previous nil))
      (erase-buffer)
      (magit-insert-section (triage-context-root)
        (when (and (integerp truncated) (> truncated 0))
          (insert (propertize (format "%d older cards not shown.\n" truncated)
                              'font-lock-face 'triage-muted)))
        (if (null items)
            (insert "No cards in this thread.\n")
          (dolist (item items)
            (let* ((card (alist-get 'card item))
                   (ref (car (alist-get 'refs card)))
                   (anchor-p (equal (alist-get 'id card) anchor)))
              (when anchor-p
                (setq anchor-at (point)))
              (triage-render-context-item
               card (alist-get 'swipes item) anchor-p
               (and (stringp ref) (not (string-empty-p ref))
                    (equal ref previous)))
              (setq previous ref))))
      (goto-char (or anchor-at (point-min)))))))

(defun triage-context--load (buffer id)
  "Fetch the thread of card ID into BUFFER."
  (let ((token (with-current-buffer buffer
                 (setq triage-context--token (1+ triage-context--token)))))
    (triage-context--show-text buffer "Loading context…")
    (cl-flet ((answer (fn)
                (when (and (buffer-live-p buffer)
                           (eql token (buffer-local-value
                                       'triage-context--token buffer)))
                  (funcall fn))))
      (triage-api-request
       'get (triage-api-card-path id "context")
       :then (lambda (body)
               (answer (lambda ()
                         (triage-context--show-body buffer body))))
       :else (lambda (_status msg)
               (answer (lambda ()
                         (triage-context--show-text
                          buffer
                          (format "Context could not be loaded: %s" msg)))))))))

(defun triage-context-refresh ()
  "Fetch the context thread again."
  (interactive)
  (triage-context--load (current-buffer) triage-context--id))

(defun triage-context-open (id)
  "Open the thread of cards around card ID in the context buffer."
  (let ((buffer (get-buffer-create "*triage context*")))
    (with-current-buffer buffer
      (unless (derived-mode-p 'triage-context-mode)
        (triage-context-mode))
      (setq triage-context--id id))
    (pop-to-buffer buffer)
    (triage-context--load buffer id)))

(provide 'triage-history)

;;; triage-history.el ends here
