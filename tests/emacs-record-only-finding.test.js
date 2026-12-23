const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const path = require('node:path');
const test = require('node:test');

const root = path.join(__dirname, '..');
const cardSource = JSON.stringify(path.join(root, 'emacs', 'triage-card.el'));
const renderSource = JSON.stringify(path.join(root, 'emacs', 'triage-render.el'));
const harness = `
(progn
  (require 'subr-x)
  (load ${cardSource} nil t)
  (defconst triage-render--indent "  ")
  (defun triage-render--present-p (text)
    (and (stringp text) (not (string-blank-p text))))
  (defun triage-render--face (text _face) text)
  (defun triage-render--gap () nil)
  (defvar triage-test-heading nil)
  (defmacro magit-insert-section (_section &rest body)
    (cons 'progn body))
  (defun magit-insert-heading (heading)
    (setq triage-test-heading heading))
  (catch 'loaded
    (with-temp-buffer
      (insert-file-contents ${renderSource})
      (goto-char (point-min))
      (condition-case nil
          (while t
            (let ((form (read (current-buffer))))
              (when (and (eq (car-safe form) 'defun)
                         (eq (cadr form) 'triage-render-context-item))
                (eval form)
                (throw 'loaded t))))
        (end-of-file (error "triage-render-context-item is missing"))))
)
  (let ((card '((id . "f1") (kind . "finding") (record_only . t)
                (title . "Recorded finding"))))
    (let ((triage-test-heading nil))
      (with-temp-buffer
        (triage-render-context-item
         card '(((action . "done") (reason . "recorded"))) nil nil))
      (unless (string-match-p "finding · Recorded ·" triage-test-heading)
        (error "recorded finding heading was %S" triage-test-heading))
      (when (string-match-p "finding · Waiting on you ·" triage-test-heading)
        (error "recorded finding was still labeled as waiting"))))
)
`;

test('Emacs context labels recorded record-only findings as Recorded', () => {
  const result = spawnSync('emacs', ['--batch', '-Q', '--eval', harness], {
    cwd: root,
    encoding: 'utf8',
  });

  assert.equal(result.status, 0, `${result.stdout}${result.stderr}`);
});

const cardFile = JSON.stringify(path.join(root, 'emacs', 'triage-card.el'));
const apiFile = JSON.stringify(path.join(root, 'emacs', 'triage-api.el'));
const queueFile = JSON.stringify(path.join(root, 'emacs', 'triage-queue.el'));
const inboxFile = JSON.stringify(path.join(root, 'emacs', 'triage-inbox.el'));
const actionHarness = `
(progn
  (require 'cl-lib)
  (require 'subr-x)
  (require 'url-util)
  (load-file ${cardFile})
  (defun triage-test--load-defuns (file names)
    (with-temp-buffer
      (insert-file-contents file)
      (goto-char (point-min))
      (condition-case nil
          (while (and names (not (eobp)))
            (let ((form (read (current-buffer))))
              (when (and (eq (car-safe form) 'defun)
                         (memq (cadr form) names))
                (eval form t)
                (setq names (delq (cadr form) names)))))
        (end-of-file nil)))
    (when names (error "Missing definitions in %s: %S" file names)))
  (cl-defstruct (triage-draft (:constructor triage-draft--make))
    (note "") (other "") (step 0) (answers nil) (executor "") (executor-thinking "") (edit nil))
  (defvar triage-test--draft nil)
  (defvar triage-test--requests nil)
  (defvar triage-test--launches nil)
  (defvar triage-queue-cards nil)
  (defvar triage-queue-hidden nil)
  (defvar triage-queue-status nil)
  (defvar triage-queue-counts nil)
  (defvar triage-queue-shown-id nil)
  (defvar triage-queue--advance nil)
  (defvar triage-queue--inflight (make-hash-table :test #'equal))
  (defvar triage-queue--remote-until 0.0)
  (defvar triage-queue-update-hook nil)
  (defun triage-queue-draft (_card) triage-test--draft)
  (defun triage-test--prepare (card)
    (setq triage-test--draft (triage-draft--make)
          triage-test--requests nil
          triage-test--launches nil
          triage-queue-cards (list card)
          triage-queue-shown-id (alist-get 'id card)
          triage-queue--advance nil
          triage-queue--inflight (make-hash-table :test #'equal)
          triage-queue-update-hook nil))
  (defun triage-api-request (method path &rest args)
    (push (list method path (plist-get args :body)) triage-test--requests))
  (defun triage-launch-dispatch (&rest args)
    (push args triage-test--launches))
  (triage-test--load-defuns ${apiFile} '(triage-api-card-path))
  (triage-test--load-defuns ${queueFile}
                            '(triage-queue-find triage-queue-act
                              triage-queue--run triage-queue--guarded-p))
  (triage-test--load-defuns ${inboxFile}
                            '(triage-inbox--or-null triage-inbox--note-value triage-inbox--record-text
                              triage-inbox--act triage-inbox--other
                              triage-inbox--answer-option triage-inbox--pick
                              triage-inbox--refinement triage-inbox--step
                              triage-inbox--guarded-p))
  (let ((failures nil))
    (cl-labels ((check (ok format &rest args)
                       (unless ok (push (apply #'format format args) failures))))
      (let ((record-only '((id . "ro") (kind . "finding") (record_only . t)))
            (ordinary '((id . "plain") (kind . "finding")
                        (options . (((label . "Send")))))))
        (dolist (id '(dispatch-new fix act plan-into))
          (check (triage-card-offers-p record-only id 0)
                 "%s was not offered on a record-only card" id))
        (check (triage-card-offers-p ordinary 'dispatch-new 0)
               "Dispatch was not offered on an ordinary finding"))
      (let ((card '((id . "ro-dispatch") (kind . "finding") (record_only . t)
                    (title . "T") (options . (((label . "Send")))))))
        (triage-test--prepare card)
        (triage-queue-act card "dispatch" '((mode . "goal") (task . "act")))
        (check (null (triage-queue-find "ro-dispatch"))
               "a record-only dispatch kept its card in the queue")
        (check (equal (caar triage-test--requests) 'post)
               "a record-only dispatch posted nothing"))
      (let ((card '((id . "ro-option") (kind . "finding") (record_only . t)
                    (options . (((label . "Send")))))))
        (triage-test--prepare card)
        (setf (triage-draft-other triage-test--draft) "typed detail")
        (setf (triage-draft-note triage-test--draft) "check")
        (triage-inbox--pick card 0)
        (check (equal triage-test--requests
                      '((post "/v1/cards/ro-option/answer"
                              ((option . 0) (text . "typed detail")
                               (note . "check")))))
               "record-only option did not post its answer: %S"
               triage-test--requests)
        (check (null triage-test--launches)
               "record-only option launched a session"))
      (let ((card '((id . "ro-empty") (kind . "finding")
                    (record_only . t) (options))))
        (triage-test--prepare card)
        (cl-letf (((symbol-function 'read-string)
                   (lambda (&rest _) "typed answer")))
          (triage-inbox--pick card 0))
        (check (equal triage-test--requests
                      '((post "/v1/cards/ro-empty/answer"
                              ((option . :null) (text . "typed answer")
                               (note . :null)))))
               "record-only text did not post its answer: %S"
               triage-test--requests)
        (check (null triage-test--launches)
               "record-only text launched a session"))
      (let ((card '((id . "plain") (kind . "finding")
                    (options . (((label . "Send")))))))
        (triage-test--prepare card)
        (triage-inbox--pick card 0)
        (check (= (length triage-test--launches) 1)
               "an ordinary finding did not go through dispatch")
        (check (null triage-test--requests)
               "an ordinary finding posted an answer instead of dispatching"))
      (let ((card '((id . "ro") (kind . "finding") (record_only . t)
                    (title . "T") (options . (((label . "Send")))))))
        (check (equal (triage-card-result-message
                       card "answer" '((option . 0) (text . :null)))
                      "Recorded Send · T")
               "an option answer was not reported as Recorded")
        (check (equal (triage-card-result-message
                       card "answer" '((option . :null) (text . "line one")))
                      "Recorded line one · T")
               "a text answer was not reported as Recorded")
        (let ((card '((id . "ro-needs") (kind . "finding") (record_only . t)
                      (title . "T")
                      (options . (((label . "Send my text below") (needs . "text"))
                                  ((label . "Refine") (needs . "text_or_note")))))))
          (triage-test--prepare card)
          (setf (triage-draft-note triage-test--draft) "a note")
          (cl-letf (((symbol-function 'read-string)
                     (lambda (&rest _) (error "should not prompt when the note fills in"))))
            (triage-inbox--pick card 1))
          (check (equal triage-test--requests
                        '((post "/v1/cards/ro-needs/answer"
                                ((option . 1) (text . :null) (note . "a note")))))
                 "a text-or-note option with a note did not post the note: %S"
                 triage-test--requests)
          (triage-test--prepare card)
          (cl-letf (((symbol-function 'read-string) (lambda (&rest _) "typed body")))
            (triage-inbox--pick card 1))
          (check (equal triage-test--requests
                        '((post "/v1/cards/ro-needs/answer"
                                ((option . 1) (text . "typed body") (note . :null)))))
                 "a text-or-note option with no note did not post the typed body: %S"
                 triage-test--requests)
          (triage-test--prepare card)
          (cl-letf (((symbol-function 'read-string) (lambda (&rest _) "  ")))
            (let ((refused (condition-case err
                               (progn (triage-inbox--pick card 1) nil)
                             (user-error (cadr err)))))
              (check (equal refused "Type in Your text or the note before choosing Refine")
                     "a blank refine did not refuse with the message: %S" refused)))
          (check (null triage-test--requests)
                 "a blank refine posted an answer: %S" triage-test--requests)))
      (when failures
        (error "%s" (string-join (nreverse failures) "; ")))))
)
`;

test('Emacs record-only cards offer launches, post answers and report Recorded', () => {
  const result = spawnSync('emacs', ['--batch', '-Q', '--eval', actionHarness], {
    cwd: root,
    encoding: 'utf8',
  });

  assert.equal(result.status, 0, `${result.stdout}${result.stderr}`);
});
