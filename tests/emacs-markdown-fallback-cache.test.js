const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const path = require('node:path');
const test = require('node:test');

const source = JSON.stringify(path.join(__dirname, '..', 'emacs', 'triage-render.el'));
const harness = `
(progn
  (require 'cl-lib)
  (require 'subr-x)
  (let ((loaded-cache nil)
        (loaded-renderer nil))
    (with-temp-buffer
      (insert-file-contents ${source})
      (goto-char (point-min))
      (catch 'loaded
        (while t
          (let ((form (read (current-buffer))))
            (when (and (eq (car-safe form) 'defvar)
                       (eq (cadr form) 'triage-render--markdown-cache))
              (eval form)
              (setq loaded-cache t))
            (when (and (eq (car-safe form) 'defun)
                       (eq (cadr form) 'triage-render-markdown))
              (eval form)
              (setq loaded-renderer t)
              (when loaded-cache
                (throw 'loaded t)))))))
    (unless (and loaded-cache loaded-renderer)
      (error "Could not load Markdown renderer from source")))
  (let ((triage-render--markdown-cache
         (make-hash-table :test #'equal :weakness 'value))
        (text (copy-sequence "plain fallback report body"))
        (original-require (symbol-function 'require)))
    (cl-letf (((symbol-function 'require)
               (lambda (feature &optional filename noerror)
                 (if (eq feature 'markdown-mode)
                     nil
                   (funcall original-require feature filename noerror)))))
      (unless (eq (triage-render-markdown text) text)
        (error "Fallback did not return its input unchanged"))
      (unless (null (gethash text triage-render--markdown-cache))
        (error "Fallback retained the report body in its cache"))))
)
`;

test('Emacs Markdown fallback does not cache report bodies', () => {
  const result = spawnSync('emacs', ['--batch', '-Q', '--eval', harness], {
    cwd: path.join(__dirname, '..'),
    encoding: 'utf8',
  });
  assert.equal(result.status, 0, `${result.stdout}${result.stderr}`);
});
