const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const { join } = require('node:path');
const test = require('node:test');

const projectRoot = join(__dirname, '..');
const resultMarker = 'TRIAGE_RELOAD_RESULT:';

function reloadMessage(serverMessage) {
  const sourcePath = JSON.stringify(join(projectRoot, 'emacs', 'triage-history.el'));
  const message = JSON.stringify(serverMessage);
  const lisp = `(progn
    (require 'cl-lib)
    (require 'derived)
    (require 'subr-x)
    (defvar magit-section-mode-map (make-sparse-keymap))
    (dolist (feature '(magit-section triage-api triage-card triage-queue triage-render))
      (provide feature))
    (load-file ${sourcePath})
    (let ((messages nil))
      (cl-letf (((symbol-function 'triage-history--current)
                 (lambda () '((card . ((id . "x") (title . "Test card"))))))
                ((symbol-function 'triage-api-card-path)
                 (lambda (&rest _) "/v1/cards/x/reload"))
                ((symbol-function 'triage-api-request)
                 (lambda (_method _path &rest options)
                   (funcall (plist-get options :else) 409 ${message})))
                ((symbol-function 'message)
                 (lambda (format-string &rest args)
                   (push (apply #'format format-string args) messages))))
        (triage-history-reload))
      (princ (concat "\\n${resultMarker}"
                     (substring-no-properties (car messages))))))`;
  const result = spawnSync('emacs', ['-Q', '--batch', '--eval', lisp], {
    cwd: projectRoot,
    encoding: 'utf8',
  });
  assert.equal(result.status, 0, result.error?.message || result.stderr || result.stdout);
  const markerAt = result.stdout.lastIndexOf(resultMarker);
  assert.ok(markerAt >= 0, result.stdout || 'Emacs did not print the reload result');
  return result.stdout.slice(markerAt + resultMarker.length).trim();
}

function reloadRefusal() {
  const sourcePath = JSON.stringify(join(projectRoot, 'emacs', 'triage-history.el'));
  const lisp = `(progn
    (require 'cl-lib)
    (require 'derived)
    (require 'subr-x)
    (defvar magit-section-mode-map (make-sparse-keymap))
    (dolist (feature '(magit-section triage-api triage-card triage-queue triage-render))
      (provide feature))
    (load-file ${sourcePath})
    (let ((requests 0) (refusal nil))
      (cl-letf (((symbol-function 'triage-history--current)
                 (lambda () '((card . ((id . "x") (title . "Test card")
                                       (record_only . t))))))
                ((symbol-function 'triage-api-request)
                 (lambda (&rest _) (setq requests (1+ requests)))))
        (setq refusal (condition-case err
                          (progn (triage-history-reload) nil)
                        (user-error (error-message-string err)))))
      (princ (concat "\\n${resultMarker}" (format "%s|%d" refusal requests)))))`;
  const result = spawnSync('emacs', ['-Q', '--batch', '--eval', lisp], {
    cwd: projectRoot,
    encoding: 'utf8',
  });
  assert.equal(result.status, 0, result.error?.message || result.stderr || result.stdout);
  const markerAt = result.stdout.lastIndexOf(resultMarker);
  assert.ok(markerAt >= 0, result.stdout || 'Emacs did not print the reload result');
  return result.stdout.slice(markerAt + resultMarker.length).trim();
}

test('history reload keeps the exact already-queued 409 message', () => {
  assert.equal(reloadMessage('card is already queued'), 'Already queued · Test card');
});

test('history reload refuses a record-only row in the client', () => {
  assert.equal(reloadRefusal(), 'Record-only requests are re-raised by their producer|0');
});
