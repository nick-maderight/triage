const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const path = require('node:path');
const test = require('node:test');

const source = JSON.stringify(path.join(__dirname, '..', 'emacs', 'triage-inbox.el'));
const cardSource = JSON.stringify(path.join(__dirname, '..', 'emacs', 'triage-card.el'));
const harness = `
(progn
  (require 'cl-lib)
  (require 'subr-x)
  (cl-defstruct triage-draft other (step 0))
  (defvar triage-test-draft nil)
  (defvar triage-test-result nil)
  (defvar triage-test-typed nil)
  (defun triage-queue-draft (_card) triage-test-draft)
  (defun triage-inbox--answer-step (card answer)
    (setq triage-test-result (list 'step card answer)))
  (defun triage-inbox--act (card action body)
    (setq triage-test-result (list 'act card action body)))
  (defun triage-inbox--note-value (_draft) "note")
  (load ${cardSource} nil t)
  (catch 'loaded
    (with-temp-buffer
      (insert-file-contents ${source})
      (goto-char (point-min))
      (condition-case nil
          (while t
            (let ((form (read (current-buffer))))
              (when (and (eq (car-safe form) 'defun)
                         (eq (cadr form) 'triage-inbox--other))
                (eval form)
                (throw 'loaded t))))
        (end-of-file (error "triage-inbox--other is missing"))))
  )
  (let ((triage-test-typed "  ordinary answer  ")
        (triage-test-draft (make-triage-draft :other ""))
        (triage-test-result nil)
        (card '((id . "ordinary") (kind . "ask"))))
    (cl-letf (((symbol-function 'read-string)
               (lambda (&rest _) triage-test-typed)))
      (triage-inbox--other card))
    (unless (and (equal (triage-draft-other triage-test-draft) triage-test-typed)
                 (equal triage-test-result
                        (list 'act card "answer"
                              (list (cons 'option :null)
                                    (cons 'text "ordinary answer")
                                    (cons 'note "note")))))
      (error "ordinary Other did not trim the submitted input")))
  (let ((triage-test-typed "  retained record-only text  ")
        (triage-test-draft (make-triage-draft :other ""))
        (triage-test-result nil)
        (card '((id . "record-only") (kind . "finding") (record_only . t))))
    (unless (triage-card-other-allowed-p card 0)
      (error "record-only finding did not offer Other"))
    (cl-letf (((symbol-function 'read-string)
               (lambda (&rest _) triage-test-typed)))
      (triage-inbox--other card))
    (unless (and (equal (triage-draft-other triage-test-draft) triage-test-typed)
                 (equal triage-test-result
                        (list 'act card "answer"
                              (list (cons 'option :null)
                                    (cons 'text triage-test-typed)
                                    (cons 'note "note")))))
      (error "record-only Other did not preserve the original input")))
  (let ((triage-test-typed "    ")
        (triage-test-draft (make-triage-draft :other ""))
        (triage-test-result nil)
        (card '((id . "blank")))
        signaled)
    (setq signaled
          (condition-case nil
              (progn
                (cl-letf (((symbol-function 'read-string)
                           (lambda (&rest _) triage-test-typed)))
                  (triage-inbox--other card))
                nil)
            (user-error t)))
    (unless (and signaled
                 (null triage-test-result)
                 (equal (triage-draft-other triage-test-draft) ""))
      (error "blank Other input was not rejected before submission")))
)
`;

test('Emacs Other preserves record-only text, trims ordinary text, and rejects blanks', () => {
  const result = spawnSync('emacs', ['--batch', '-Q', '--eval', harness], {
    cwd: path.join(__dirname, '..'),
    encoding: 'utf8',
  });
  assert.equal(result.status, 0, `${result.stdout}${result.stderr}`);
});
