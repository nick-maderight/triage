;;; triage-queue.el --- Shared queue state, stream and actions for triage -*- lexical-binding: t; -*-

;;; Commentary:

;; This file holds the queue that every triage view reads.  It refreshes the
;; queue from the daemon, keeps the SSE stream open with backoff, and runs card
;; actions optimistically: the card leaves the queue at once and returns with
;; its draft if the daemon refuses the action.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'triage-api)
(require 'triage-card)

(defvar triage-queue-cards nil
  "Queue cards in deck order, minus cards in flight.")

(defvar triage-queue-shown-id nil
  "Id of the card the inbox shows, or nil.")

(defvar triage-queue--advance nil
  "Guard set by the deck's own action, or nil.
Until float time UNTIL, the card with ID only accepts RUN.")

(defvar triage-queue--remote-until 0.0
  "Float time before which the deck rejects actions after remote handling.")

(defvar triage-queue-counts nil
  "Counts of the queue cards by kind, from `triage-card-counts'.")

(defvar triage-queue-status nil
  "Status label the deck shows alone, or nil for every card.")

(defvar triage-queue-hidden nil
  "Cards the status filter holds back from the deck.")

(defvar triage-queue-version nil
  "Queue version the daemon reported on the last good refresh.")

(defvar triage-queue-connection 'connecting
  "Connection state: `connecting', `connected' or `reconnecting'.")

(defvar triage-queue-initialized nil
  "Non-nil after the first good queue refresh.")

(defvar triage-queue-unreachable-since nil
  "Float time when the daemon became unreachable, or nil when reachable.")

(defvar triage-queue-client-stale nil
  "Non-nil when the daemon was built from other client code than Emacs loaded.")

(defvar triage-queue--reload-tried nil
  "Daemon client hash that Emacs last reloaded itself for.")

(defvar triage-queue-update-hook nil
  "Hook run after every queue apply, local action and connection change.")

(defvar triage-queue--inflight (make-hash-table :test #'equal)
  "Hash of card id to t for actions the daemon has not answered yet.")

(defvar triage-queue--drafts (make-hash-table :test #'equal)
  "Hash of card id to the `triage-draft' typed into that card.")

(defvar triage-queue--checked (make-hash-table :test #'equal)
  "Hash of card id to an alist of question step to that step's ticked rows.")

(defvar triage-queue--refreshing nil
  "Non-nil while a queue request is in flight.")

(defvar triage-queue--dirty nil
  "Non-nil when a refresh was requested while one was in flight.")

(defvar triage-queue--stream nil
  "The SSE stream process, or nil when no stream is open.")

(defvar triage-queue--retry-delay 1
  "Seconds before the next reconnect attempt, doubled after each failure.")

(defvar triage-queue--retry-timer nil
  "Timer for the next reconnect attempt, or nil.")

(defvar triage-queue--consumers nil
  "Symbols of the views that need the queue while they are open.")

(cl-defstruct (triage-draft (:constructor triage-draft--make))
  "Text and choices typed into one card before it is sent.
EDIT is the edit of the card's option draft saved from its edit buffer,
or nil before the first save."
  (note "") (other "") (step 0) (answers nil) (executor "") (executor-thinking "")
  (edit nil))

(defun triage-queue--draft-slots ()
  "Return the slot names of `triage-draft' in order."
  (mapcar #'car (cdr (cl-struct-slot-info 'triage-draft))))

(defun triage-queue--update-drafts (old)
  "Rebuild every draft made while `triage-draft' had the slots OLD.
A reload can change the slots.  A draft of the old shape then breaks each
queue update."
  (let ((new (triage-queue--draft-slots)))
    (unless (equal old new)
      (maphash (lambda (id draft)
                 (let ((fresh (triage-draft--make)))
                   (cl-loop for slot in old
                            for index from 1
                            when (memq slot new)
                            do (setf (cl-struct-slot-value 'triage-draft slot fresh)
                                     (aref draft index)))
                   (puthash id fresh triage-queue--drafts)))
               triage-queue--drafts))))

(defun triage-queue-draft (card)
  "Return the draft for CARD, creating an empty one on first use."
  (let ((id (alist-get 'id card)))
    (or (gethash id triage-queue--drafts)
        (puthash id (triage-draft--make) triage-queue--drafts))))

(defun triage-queue-checked (card step)
  "Return the ticked rows of CARD's multi-select question STEP, in order.
They start from the rows the prompt preselects."
  (let ((ticked (assq step (gethash (alist-get 'id card) triage-queue--checked))))
    (if ticked
        (cdr ticked)
      (triage-card-recommended-rows
       (alist-get 'options (nth step (alist-get 'questions card)))))))

(defun triage-queue-toggle-checked (card step row)
  "Tick or untick ROW of CARD's multi-select question STEP."
  (let ((rows (triage-queue-checked card step)))
    (setf (alist-get step (gethash (alist-get 'id card) triage-queue--checked))
          (if (memq row rows)
              (remq row rows)
            (sort (cons row (copy-sequence rows)) #'<)))))

(defun triage-queue-drop-draft (id)
  "Forget the draft for the card with ID."
  (remhash id triage-queue--checked)
  (remhash id triage-queue--drafts))

(defun triage-queue--forget-draft (id)
  "Forget the draft for the card with ID, which left the queue unanswered.
A saved edit of its option draft goes to the kill ring, so the words survive."
  (when-let* ((draft (gethash id triage-queue--drafts))
              (edit (triage-draft-edit draft)))
    (kill-new edit)
    (message "Your edit went to the kill ring, because its card left the queue"))
  (triage-queue-drop-draft id))

(defun triage-queue-find (id)
  "Return the queue card whose id is ID, or nil."
  (cl-find id (append triage-queue-cards triage-queue-hidden)
           :key (lambda (card) (alist-get 'id card)) :test #'equal))

(defun triage-queue--cancel-retry ()
  "Cancel the pending reconnect timer, if any."
  (when (timerp triage-queue--retry-timer)
    (cancel-timer triage-queue--retry-timer))
  (setq triage-queue--retry-timer nil))

(defun triage-queue--schedule-retry ()
  "Arm the reconnect timer and double the delay, capped at 30 seconds."
  (triage-queue--cancel-retry)
  (setq triage-queue--retry-timer
        (run-at-time triage-queue--retry-delay nil #'triage-queue--reconnect))
  (setq triage-queue--retry-delay (min 30 (* 2 triage-queue--retry-delay))))

(defun triage-queue--stream-live-p ()
  "Return non-nil when the SSE stream process is running."
  (and (processp triage-queue--stream)
       (process-live-p triage-queue--stream)))

(defun triage-queue--reconnect ()
  "Restore the stream, or refresh when it is open, while anyone is subscribed."
  (setq triage-queue--retry-timer nil)
  (when triage-queue--consumers
    (if (triage-queue--stream-live-p)
        (triage-queue-refresh)
      ;; Starting the stream refreshes the queue, so no second refresh is needed.
      (triage-queue--start-stream))))

(defun triage-queue--start-stream ()
  "Open the SSE stream, cancel any pending retry, and refresh the queue."
  (triage-queue--cancel-retry)
  (setq triage-queue--stream
        (triage-api-stream (lambda (_data) (triage-queue-refresh))
                           #'triage-queue--stream-closed))
  (triage-queue-refresh))

(defun triage-queue--stream-closed ()
  "Clear the stream and schedule a reconnect while anyone is subscribed."
  (setq triage-queue--stream nil)
  (when triage-queue--consumers
    (setq triage-queue-connection 'reconnecting)
    (unless triage-queue-unreachable-since
      (setq triage-queue-unreachable-since (float-time)))
    (run-hooks 'triage-queue-update-hook)
    (triage-queue--schedule-retry)))

(defun triage-queue-subscribe (who)
  "Add WHO as a consumer and open the stream when none is live."
  (cl-pushnew who triage-queue--consumers)
  (unless (triage-queue--stream-live-p)
    (triage-queue--start-stream)))

(defun triage-queue-unsubscribe (who)
  "Remove WHO as a consumer and close the stream when none remain."
  (setq triage-queue--consumers (delq who triage-queue--consumers))
  (unless triage-queue--consumers
    (when (processp triage-queue--stream)
      (delete-process triage-queue--stream))
    (setq triage-queue--stream nil)
    (triage-queue--cancel-retry)
    (setq triage-queue--retry-delay 1
          triage-queue-unreachable-since nil
          triage-queue-connection 'connecting)
    (run-hooks 'triage-queue-update-hook)))

(defun triage-queue--queue-body-p (body)
  "Return non-nil when BODY is a queue response with a list of cards."
  (and (listp body)
       (assq 'cards body)
       (listp (alist-get 'cards body))))

(defun triage-queue--run (verb body)
  "Return the repeatable action for VERB and BODY, or nil."
  (cond ((member verb '("skip" "later")) verb)
        ((and (equal verb "answer")
              (eq (alist-get 'option body) :null)
              (eq (alist-get 'text body) :null))
         "ack")))

(defun triage-queue--guarded-p (card verb body)
  "Return non-nil when VERB with BODY must not run on CARD."
  (let ((now (float-time))
        (advance triage-queue--advance)
        (run (triage-queue--run verb body)))
    (or (< now triage-queue--remote-until)
        (and advance
             (< now (nth 0 advance))
             (equal (nth 1 advance) (alist-get 'id card))
             (not (and run (equal run (nth 2 advance))))))))

(defun triage-queue--deck (incoming)
  "Return INCOMING cards in deck order, minus cards in flight."
  (let ((by-id (make-hash-table :test #'equal))
        (hand (or (cl-position triage-queue-shown-id triage-queue-cards
                               :key (lambda (card) (alist-get 'id card)) :test #'equal)
                  0))
        deck)
    (dolist (card incoming)
      (puthash (alist-get 'id card) card by-id))
    (dolist (card triage-queue-cards)
      (let* ((id (alist-get 'id card))
             (fresh (gethash id by-id)))
        (when (and fresh (not (gethash id triage-queue--inflight)))
          (push fresh deck)
          (remhash id by-id))))
    (setq deck (nreverse deck))
    (dolist (card (triage-card-sort incoming))
      (let ((id (alist-get 'id card)))
        (when (and (gethash id by-id) (not (gethash id triage-queue--inflight)))
          (let ((at (min (length deck) (max 4 (+ hand 4)))))
            (while (and (< at (length deck))
                        (not (triage-card-less-p card (nth at deck))))
              (setq at (1+ at)))
            (setq deck (append (cl-subseq deck 0 at) (list card) (nthcdr at deck)))
            (remhash id by-id)))))
    deck))

(defun triage-queue--finished-p (card incoming)
  "Return non-nil when CARD of INCOMING needs nothing more.
A finished report whose step is closed and whose session has no question
queued.  A priority 5 card is acknowledged with its list instead."
  (and (equal (alist-get 'kind card) "info")
       (not (eql (alist-get 'priority card) 5))
       (member (alist-get 'status card) '("complete" "complete-pending-verification"))
       (let ((task (or (alist-get 'task (alist-get 'star card)) "")))
         (and (string-match-p "\\`Plan into\\b" task)
              (not (string-prefix-p "Plan into + Investigate" task))))
       (not (alist-get 'action (alist-get 'star card)))
       (not (cl-some (lambda (other)
                       (and (not (equal (alist-get 'kind other) "info"))
                            (equal (alist-get 'uri (alist-get 'source other))
                                   (alist-get 'uri (alist-get 'source card)))))
                     incoming))))

(defun triage-queue--status-p (card)
  "Return non-nil when CARD belongs in the deck under the status filter."
  (or (null triage-queue-status)
      (equal (plist-get (triage-card-status card) :label) triage-queue-status)))

(defun triage-queue--filter (status)
  "Deal the present cards with STATUS into the deck.
Deal every card when STATUS is nil or no card has it."
  (let ((present (triage-card-sort (append triage-queue-cards triage-queue-hidden nil))))
    (setq triage-queue-status status
          triage-queue-cards (cl-remove-if-not #'triage-queue--status-p present))
    (unless triage-queue-cards
      (setq triage-queue-status nil
            triage-queue-cards present))
    (setq triage-queue-hidden
          (cl-remove-if (lambda (card) (memq card triage-queue-cards)) present))))

(declare-function triage-reload "triage")

(defun triage-queue--reload ()
  "Reload the client, then refresh the queue to clear the stale warning."
  (triage-reload)
  (triage-queue-refresh))

(defun triage-queue--reload-when-copied (built)
  "Reload the client once its files on disk hash to BUILT, the daemon's copy.
Each BUILT gets one try, so a client that fails to load does not loop."
  (when (and (not (equal built triage-queue--reload-tried))
             ;; A file can be missing for a moment while a sync replaces it.
             (equal built (ignore-error file-error
                            (triage-api-client-hash
                             (file-name-directory (symbol-file 'triage-api-url 'defun))))))
    (setq triage-queue--reload-tried built)
    (run-with-idle-timer 1 nil #'triage-queue--reload)))

(defun triage-queue--apply (body)
  "Replace the queue with the good queue response BODY and prune drafts."
  (let* ((incoming (alist-get 'cards body))
         (known (make-hash-table :test #'equal))
         stale)
    (dolist (card incoming)
      (puthash (alist-get 'id card) t known))
    (maphash (lambda (id _) (puthash id t known)) triage-queue--inflight)
    (maphash (lambda (id _) (unless (gethash id known) (push id stale)))
             triage-queue--drafts)
    (mapc #'triage-queue--forget-draft stale)
    (setq triage-queue-hidden
          (cl-remove-if-not (lambda (card)
                              (and (not (triage-queue--status-p card))
                                   (not (gethash (alist-get 'id card) triage-queue--inflight))))
                            incoming))
    (setq triage-queue-cards
          (triage-queue--deck
           (cl-remove-if (lambda (card) (memq card triage-queue-hidden)) incoming)))
    (when (and (null triage-queue-cards) triage-queue-hidden)
      (triage-queue--filter nil))
    (setq triage-queue-counts (triage-card-counts (append triage-queue-cards triage-queue-hidden))
          triage-queue-version (alist-get 'version body)
          triage-queue-client-stale (let ((built (alist-get 'emacs body)))
                                      (and built (not (equal built triage-api-client-sha))))
          triage-queue-connection 'connected
          triage-queue-initialized t
          triage-queue-unreachable-since nil
          triage-queue--retry-delay 1)
    (triage-queue--cancel-retry)
    (when triage-queue-client-stale
      (triage-queue--reload-when-copied (alist-get 'emacs body)))
    (run-hooks 'triage-queue-update-hook)))

(defun triage-queue--refresh-failed (reason)
  "Record a failed queue refresh for REASON and schedule a retry."
  (when (eq triage-queue-connection 'connected)
    (message "Queue refresh failed: %s" reason))
  (setq triage-queue-connection 'reconnecting)
  (unless triage-queue-unreachable-since
    (setq triage-queue-unreachable-since (float-time)))
  (run-hooks 'triage-queue-update-hook)
  (triage-queue--schedule-retry))

(defun triage-queue--finish-refresh ()
  "Clear the refreshing flag and run again if a refresh was requested meanwhile."
  (setq triage-queue--refreshing nil)
  (when triage-queue--dirty
    (setq triage-queue--dirty nil)
    (triage-queue-refresh)))

(defun triage-queue-refresh ()
  "Fetch the queue from the daemon and apply it.
A refresh requested while one is in flight runs again once it finishes."
  (if triage-queue--refreshing
      (setq triage-queue--dirty t)
    (setq triage-queue--refreshing t)
    (triage-api-request
     'get "/v1/queue"
     :then (lambda (body)
             (unwind-protect
                 (if (triage-queue--queue-body-p body)
                     (triage-queue--apply body)
                   (triage-queue--refresh-failed "Unexpected queue response"))
               (triage-queue--finish-refresh)))
     :else (lambda (_status reason)
             (unwind-protect
                 (triage-queue--refresh-failed reason)
               (triage-queue--finish-refresh))))))

(defun triage-queue--settle (id)
  "Remove ID from the in-flight set and refresh the queue."
  (remhash id triage-queue--inflight)
  (triage-queue-refresh))

(defun triage-queue-act (card verb body)
  "Run VERB with BODY on CARD, removing it until the daemon responds.
Return nil if CARD is absent or guarded, else t."
  (let* ((id (alist-get 'id card))
         (queued (triage-queue-find id)))
    (when (and queued (not (triage-queue--guarded-p queued verb body)))
      (puthash id t triage-queue--inflight)
      (setq triage-queue-cards (delq queued triage-queue-cards)
            triage-queue-counts (triage-card-counts (append triage-queue-cards triage-queue-hidden)))
      (when (and (null triage-queue-cards) triage-queue-hidden)
        (triage-queue--filter nil))
      (message "%s" (triage-card-result-message queued verb body))
      (run-hooks 'triage-queue-update-hook)
      (setq triage-queue--advance
            (list (+ (float-time) 0.5) triage-queue-shown-id
                  (triage-queue--run verb body)))
      (triage-api-request
       'post (triage-api-card-path id verb)
       :body body
       :then (lambda (_response)
               (triage-queue-drop-draft id)
               (triage-queue--settle id))
       :else (lambda (status reason)
               (if (memq status '(409 404))
                  (progn
                    (message "Already handled elsewhere · %s"
                             (triage-card-title-of queued))
                    (triage-queue--forget-draft id))
                 (message "%s" (propertize (format "! %s · %s" reason
                                                   (triage-card-title-of queued))
                                           'face 'error)))
               (triage-queue--settle id)))
      t)))

(defun triage-queue-remind (card check minutes)
  "Bring CHECK of CARD back as a card of its own after MINUTES.
CHECK is an index into the card's checks, or :null for every check.
CARD stays in the queue, because a reminder answers nothing."
  (unless (triage-queue--guarded-p card "remind" nil)
    (let ((title (triage-card-title-of card)))
      (triage-api-request
       'post (triage-api-card-path (alist-get 'id card) "remind")
       :body `((check . ,check) (minutes . ,minutes))
       :then (lambda (_response)
               (message "Reminder set · %s" title)
               (triage-queue-refresh))
       :else (lambda (_status reason)
               (message "%s" (propertize (format "! %s · %s" reason title) 'face 'error))
               (triage-queue-refresh))))))

(defun triage-queue-finished ()
  "Return the cards in the deck that need nothing more.
A priority 5 card does.  So does a finished Fix or Act report whose
step is closed and whose session has no question queued."
  (let ((present (append triage-queue-cards triage-queue-hidden)))
    (cl-remove-if-not (lambda (card) (triage-queue--finished-p card present))
                      triage-queue-cards)))

(defun triage-queue-close-cards (cards)
  "Close CARDS one request at a time, then refresh the queue."
  (let ((cards (copy-sequence cards)))
    (dolist (card cards)
      (puthash (alist-get 'id card) t triage-queue--inflight))
    (setq triage-queue-cards (cl-remove-if (lambda (card) (memq card cards)) triage-queue-cards)
          triage-queue-counts (triage-card-counts (append triage-queue-cards triage-queue-hidden)))
    (triage-queue--filter triage-queue-status)
    (run-hooks 'triage-queue-update-hook)
    (triage-queue--close-next cards)))

(defun triage-queue-close-finished ()
  "Close the finished cards on show, one request at a time, then refresh."
  (let ((cards (triage-queue-finished)))
    (if cards
        (triage-queue-close-cards cards)
      (user-error "No finished cards on show"))))

(defun triage-queue--close-next (cards)
  "Close the first of CARDS, then the rest in order."
  (if (null cards)
      (triage-queue-refresh)
    (let* ((card (car cards))
           (id (alist-get 'id card))
           (ack (eql (alist-get 'priority card) 5))
           (verb (if ack "answer" "close"))
           (body (if ack '((option . :null) (text . :null)) nil)))
      (puthash id t triage-queue--inflight)
      (triage-api-request
       'post (triage-api-card-path id verb)
       :body body
       :then (lambda (_response)
               (remhash id triage-queue--inflight)
               (triage-queue--close-next (cdr cards)))
       :else (lambda (status reason)
               (remhash id triage-queue--inflight)
               (unless (memq status '(404 409))
                 (message "! %s · %s" reason (triage-card-title-of card)))
               (triage-queue--close-next (cdr cards)))))))

(provide 'triage-queue)
;;; triage-queue.el ends here
