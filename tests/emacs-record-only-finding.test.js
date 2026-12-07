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
