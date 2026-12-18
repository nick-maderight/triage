const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const path = require('node:path');
const test = require('node:test');

const source = JSON.stringify(path.join(__dirname, '..', 'emacs', 'triage-inbox.el'));
const harness = `
(progn
  (require 'subr-x)
  (defvar triage-queue-cards nil)
  (defvar triage-queue-shown-id nil)
  (defvar triage-queue-connection 'connecting)
  (defvar triage-queue-initialized nil)
  (defvar triage-queue-unreachable-since nil)
  (defvar triage-queue-client-stale nil)
  (defvar triage-inbox--idx 0)
  (defvar triage-inbox--shown-id nil)
  (defvar triage-inbox--shown-card nil)
  (defvar triage-inbox--width nil)
  (defvar triage-inbox--history nil)
  (defmacro magit-insert-section (_section &rest body)
    (cons 'progn body))
  (defun triage-render--width () 80)
  (defun triage-inbox--pin-sync ())
  (define-derived-mode triage-inbox-mode fundamental-mode "Triage")
  (let ((remaining '(triage-inbox--offline-p
                     triage-inbox--hints
                     triage-inbox--insert-history
                     triage-inbox--insert-empty
                     triage-inbox--render)))
    (with-temp-buffer
      (insert-file-contents ${source})
      (goto-char (point-min))
      (condition-case nil
          (while t
            (let ((form (read (current-buffer))))
              (when (and (eq (car-safe form) 'defun)
                         (memq (cadr form) remaining))
                (eval form t)
                (setq remaining (delq (cadr form) remaining)))))
        (end-of-file nil)))
    (unless (null remaining)
      (error "Missing inbox definitions: %S" remaining)))
  (let ((triage-queue-cards nil)
        (triage-queue-shown-id nil)
        (triage-queue-connection 'connecting)
        (triage-queue-initialized nil)
        (triage-queue-unreachable-since nil)
        (triage-inbox--idx 0)
        (triage-inbox--shown-id nil)
        (triage-inbox--shown-card nil)
        (triage-inbox--width nil)
        (triage-inbox--history '(:loaded nil)))
    (with-temp-buffer
      (triage-inbox-mode)
      (triage-inbox--render)
      (princ (buffer-string))))
)
`;

test('Emacs inbox shows loading before the first connected queue arrives', () => {
  const result = spawnSync('emacs', ['--batch', '-Q', '--eval', harness], {
    cwd: path.join(__dirname, '..'),
    encoding: 'utf8',
  });
  assert.equal(result.status, 0, `${result.stdout}${result.stderr}`);
  assert.match(result.stdout, /Loading inbox…/);
  assert.doesNotMatch(result.stdout, /Inbox zero|Nothing is waiting on you\./);
});
