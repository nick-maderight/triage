;;; triage-inbox-test.el --- ERT tests for deck navigation -*- lexical-binding: t; -*-

;;; Commentary:
;; Tests for the Emacs inbox's position after local card actions.

;;; Code:
(require 'ert)
(require 'triage-inbox)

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
            triage-inbox--top first)
      (puthash "c2" t triage-queue--inflight)
      (setq triage-queue-cards (list first third))
      (cl-letf (((symbol-function 'triage-inbox--render) #'ignore))
        (triage-inbox--apply))
      (should (= triage-inbox--idx 1)))))

(ert-deftest triage-inbox-test-later-defers-an-hour-without-asking ()
  "Later defers the shown card for 60 minutes and asks nothing."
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
      (should (equal sent '("c1" "later" ((minutes . 60))))))))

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
             triage-inbox--top (car triage-queue-cards)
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
(provide 'triage-inbox-test)
;;; triage-inbox-test.el ends here
