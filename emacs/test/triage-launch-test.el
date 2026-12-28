;;; triage-launch-test.el --- ERT tests for launch options -*- lexical-binding: t; -*-

;;; Commentary:
;; Tests for choosing launch settings without leaving the keyboard.

;;; Code:
(require 'ert)
(require 'triage)

(defun triage-launch-test--sheet (kind mode task)
  "Turn the current buffer into a drawn launch sheet of KIND in MODE and TASK."
  (triage-launch-mode)
  (setq triage-launch--kind kind
        triage-launch--context (and (eq kind 'context) "Org: Child\n")
        triage-launch--catalogs nil)
  (triage-launch--set-mode mode)
  (triage-launch--set-task task)
  (triage-launch--draw))

;; Option rows keep one-key setting changes; launch stays on C-c C-c.
(ert-deftest triage-launch-test-option-rows-take-one-key ()
  "One key on the option rows acts at once, while the body still takes text."
  (with-temp-buffer
    (triage-launch-test--sheet 'dispatch "goal" "investigate")
    (triage-launch-edit)
    (insert "typed")
    (dolist (position (list (point-min) (1- triage-launch--body-start)))
      (goto-char position)
      (should (eq (key-binding "e") #'triage-launch-set-engine))
      (should (eq (key-binding "m") #'triage-launch-set-mode))
      (should (eq (key-binding "T") #'triage-launch-set-task))
      (should-not (eq (key-binding (kbd "RET")) #'triage-launch-submit))
      (should (eq (key-binding (kbd "C-c C-c")) #'triage-launch-submit))
      (should (eq (key-binding "q") #'triage-launch-cancel))
      (should (eq (key-binding (kbd "TAB")) #'triage-launch-edit))
      (should (eq (key-binding "f") #'undefined)))
    (dolist (position (list triage-launch--body-start (point-max)))
      (goto-char position)
      (should (eq (key-binding "e") #'self-insert-command))
      (should (eq (key-binding "q") #'self-insert-command))
      (should (eq (key-binding (kbd "C-c C-c")) #'triage-launch-submit))
      (should (eq (key-binding (kbd "RET")) #'newline))
      (should (eq (key-binding (kbd "<backtab>")) #'triage-launch-options)))
    (goto-char (+ triage-launch--body-start 2))
    (triage-launch-options)
    (should (= (point) (point-min)))
    (triage-launch-edit)
    (should (= (point) (+ triage-launch--body-start 2)))))

(ert-deftest triage-launch-test-a-redraw-keeps-point-in-its-zone ()
  "A redraw, such as a model catalog arriving, leaves point in the text or on its row."
  (with-temp-buffer
    (triage-launch-test--sheet 'compose "goal" "fix")
    (triage-launch-edit)
    (triage-launch--draw)
    (should (= (point) triage-launch--body-start))
    (should (eq (key-binding "e") #'self-insert-command))
    (insert "abc")
    (goto-char triage-launch--body-start)
    (triage-launch--draw)
    (should (= (point) triage-launch--body-start))
    (goto-char (point-min))
    (forward-line 5)
    (let ((row (point)))
      (triage-launch--draw)
      (should (= (point) row)))))

(ert-deftest triage-launch-test-a-mode-change-keeps-point-on-the-options ()
  "Picking a mode leaves the body and the point on the option rows."
  (with-temp-buffer
    (triage-launch-test--sheet 'context "goal" "investigate")
    (triage-launch--set-body "Keep this")
    (goto-char (point-min))
    (cl-letf (((symbol-function 'read-multiple-choice)
               (lambda (_prompt choices)
                 (should (equal (mapcar #'car choices) '(?g ?P ?p)))
                 (seq-find (lambda (choice) (equal (nth 1 choice) "Plan")) choices))))
      (triage-launch-set-mode))
    (should (equal triage-launch--mode "plan"))
    (should (equal (triage-launch--body) "Keep this"))
    (should (< (point) triage-launch--body-start))
    (should (string-match-p "Dispatch · Org: Child" (buffer-string)))
    (should (string-match-p "^M  Model" (buffer-string)))
    (should-not (string-match-p "^x  Exec model" (buffer-string)))
    (should-error (triage-launch-set-executor) :type 'user-error)))

(ert-deftest triage-launch-test-a-task-change-keeps-the-body ()
  "Picking a task leaves the body as it was, with point on the option rows."
  (with-temp-buffer
    (triage-launch-test--sheet 'context "goal" "investigate")
    (triage-launch--set-body "Keep this")
    (goto-char (point-min))
    (cl-letf (((symbol-function 'read-multiple-choice)
               (lambda (_prompt choices)
                 (seq-find (lambda (choice) (equal (nth 1 choice) "Act")) choices))))
      (triage-launch-set-task))
    (should (equal triage-launch--task "act"))
    (should (equal (triage-launch--body) "Keep this"))
    (should (< (point) triage-launch--body-start))))

(ert-deftest triage-launch-test-ompsdk-offers-no-tmux-session ()
  "An ompsdk launch, picked or the daemon's default, has no tmux session row."
  (with-temp-buffer
    (let ((triage-launch--daemon-engine "omp")
          (triage-launch--engine nil))
      (triage-launch-test--sheet 'compose "goal" "fix")
      (should (string-match-p "^s  tmux session" (buffer-string)))
      (should (triage-launch--offers-p "s"))
      (setq triage-launch--daemon-engine "ompsdk")
      (triage-launch--draw)
      (should-not (triage-launch--offers-p "s"))
      (should-not (string-match-p "^s  tmux session" (buffer-string)))
      (setq triage-launch--engine "ompsdk")
      (should-not (triage-launch--offers-p "s"))
      (setq triage-launch--engine "omp")
      (triage-launch--draw)
      (should (string-match-p "^s  tmux session" (buffer-string)))
      (should (triage-launch--offers-p "s")))))

(ert-deftest triage-launch-test-advanced-rows-show-only-when-expanded ()
  "Directory, Thinking, Exec model and Exec effort wait for A."
  (with-temp-buffer
    (let ((triage-launch--daemon-engine "omp")
          (triage-launch--engine nil)
          (triage-launch--advanced nil))
      (triage-launch-test--sheet 'compose "plan-into" "fix")
      (dolist (row '("^m  Mode" "^T  Task" "^s  tmux session" "^e  Engine"
                     "^M  Model" "^A  Advanced"))
        (should (string-match-p row (buffer-string))))
      (dolist (row '("^x  Exec model" "^d  Directory" "^t  Thinking" "^X  Exec effort"))
        (should-not (string-match-p row (buffer-string))))
      (should (string-match-p "^A  Advanced *hidden" (buffer-string)))
      (goto-char (point-min))
      (should (eq (key-binding "A") #'triage-launch-toggle-advanced))
      (dolist (key '("d" "t" "x" "X"))
        (should-not (triage-launch--offers-p key)))
      (should-error (triage-launch-set-directory) :type 'user-error)
      (should-error (triage-launch-set-thinking) :type 'user-error)
      (should-error (triage-launch-set-executor-effort) :type 'user-error)
      (should-error (triage-launch-set-executor) :type 'user-error)
      (triage-launch-toggle-advanced)
      (should (string-match-p "^A  Advanced *shown" (buffer-string)))
      (dolist (row '("^x  Exec model" "^d  Directory" "^t  Thinking" "^X  Exec effort"))
        (should (string-match-p row (buffer-string))))
      (triage-launch-toggle-advanced)
      (should-not (string-match-p "^t  Thinking" (buffer-string))))))
(ert-deftest triage-launch-test-exec-model-waits-for-advanced ()
  "Exec model hides with the Advanced rows, and its key waits for them."
  (with-temp-buffer
    (let ((triage-launch--daemon-engine "omp")
          (triage-launch--engine nil)
          (triage-launch--advanced nil))
      (triage-launch-test--sheet 'compose "plan-into" "fix")
      (should-not (string-match-p "^x  Exec model" (buffer-string)))
      (should-not (triage-launch--offers-p "x"))
      (should-error (triage-launch-set-executor) :type 'user-error)
      (triage-launch-toggle-advanced)
      (should (string-match-p "^x  Exec model" (buffer-string))))))

(ert-deftest triage-launch-test-dsh-sheet-offers-its-model-and-effort-rows ()
  "A dsh sheet offers Model and Thinking in every mode.
Plan into also offers the execution rows.  In Goal, the Model and Thinking
Defaults name the execution row and high."
  (with-temp-buffer
    (let ((triage-launch--daemon-engine "omp")
          (triage-launch--advanced t))
      (triage-launch-test--sheet 'compose "plan-into" "fix")
      (setq triage-launch--engine "dsh"
            triage-launch--catalogs
            '(("dsh" (engine . "dsh")
                     (default . "magpie-planner/group/planner")
                     (default_thinking . "xhigh")
                     (default_executor . "magpie-execution/group/execution")
                     (default_executor_thinking . "high")
                     (goal_default . "magpie-execution/group/execution")
                     (goal_default_thinking . "high")
                     (thinking "low" "medium" "high" "xhigh" "max")
                     (models ((selector . "magpie-planner/group/planner")
                              (name . "Planner (magpie)")
                              (efforts "low" "medium" "high" "xhigh" "max"))
                             ((selector . "magpie-execution/group/execution")
                              (name . "Execution (magpie)")
                              (efforts "low" "high" "max"))
                             ((selector . "magpie-execution/group/hy4")
                              (name . "Hy4 (magpie)")
                              (efforts "high"))))))
      (triage-launch--draw)
      (should (equal (triage-launch--effective-mode) "plan-into"))
      (dolist (key '("M" "t" "x" "X"))
        (should (triage-launch--offers-p key)))
      (should (string-match-p "^X  Exec effort" (buffer-string)))
      (should (equal (triage-launch--model-default) "Default (Planner (magpie))"))
      (should (equal (triage-launch--thinking-default) "Default (xhigh)"))
      (should (equal (triage-launch--executor-effort-default) "Default (high)"))
      (setq triage-launch--model "magpie-execution/group/hy4")
      (should (equal (triage-launch--thinking-default) "Default (dsh default)"))
      (setq triage-launch--model nil)
      (triage-launch--set-mode "goal")
      (triage-launch--draw)
      (should (triage-launch--offers-p "M"))
      (should (triage-launch--offers-p "t"))
      (should-not (triage-launch--offers-p "x"))
      (should-not (triage-launch--offers-p "X"))
      (should-not (string-match-p "^x  Exec model" (buffer-string)))
      (should (equal (triage-launch--model-default) "Default (Execution (magpie))"))
      (should (equal (triage-launch--thinking-default) "Default (high)")))))

(ert-deftest triage-launch-test-exec-effort-default-names-the-level-a-launch-runs-at ()
  "An unset execution effort names the level its model runs at, else high."
  (with-temp-buffer
    (triage-launch-mode)
    (setq triage-launch--kind 'compose
          triage-launch--mode "plan-into"
          triage-launch--engine "omp"
          triage-launch--catalogs
          '(("omp" . ((engine . "omp")
                      (thinking . ("low" "medium" "high" "max"))
                      (models . (((selector . "@smol") (name . "smol role") (level . "medium"))
                                 ((selector . "@task") (name . "task role"))))))))
    (should (equal (triage-launch--executor-effort-default) "Default (medium)"))
    (setq triage-launch--executor "@task")
    (should (equal (triage-launch--executor-effort-default) "Default (high)"))
    (setq triage-launch--executor "provider/model:max")
    (should (equal (triage-launch--executor-effort-default) "Default (max)"))
    (setq triage-launch--executor nil
          triage-launch--executor-thinking "low")
    (should (equal (triage-launch--executor-effort-text) "low"))))

(ert-deftest triage-launch-test-engine-takes-one-key ()
  "The fixed Engine choices accept one mnemonic key instead of a completion prompt."
  (with-temp-buffer
    (triage-launch-mode)
    (let (used-multiple-choice)
      (cl-letf (((symbol-function 'triage-launch--draw) #'ignore)
                ((symbol-function 'read-multiple-choice)
                 (lambda (_prompt choices)
                   (setq used-multiple-choice t)
                   (should (equal (mapcar #'car choices) '(?D ?O ?o ?d)))
                   (nth 1 choices)))
                ((symbol-function 'completing-read)
                 (lambda (&rest _args) "omp")))
        (triage-launch-set-engine))
      (should used-multiple-choice)
      (should (equal triage-launch--engine "omp")))))

(ert-deftest triage-launch-test-draw-does-not-load-a-catalog ()
  "Drawing launch options never waits for a model catalog."
  (with-temp-buffer
    (triage-launch-mode)
    (setq triage-launch--kind 'compose
          triage-launch--mode "goal"
          triage-launch--catalogs nil)
    (let (sync-called)
      (cl-letf (((symbol-function 'triage-api-request-sync)
                 (lambda (&rest _args)
                   (setq sync-called t)
                   nil)))
        (triage-launch--draw))
      (should-not sync-called))))


(ert-deftest triage-launch-test-model-catalog-loads-before-the-prompt ()
  "The model prompt waits for an asynchronous catalog without blocking Emacs."
  (with-temp-buffer
    (triage-launch-mode)
    (setq triage-launch--kind 'compose
          triage-launch--mode "goal"
          triage-launch--engine "omp"
          triage-launch--catalogs nil)
    (let (sync-called async-then prompt-called)
      (cl-letf (((symbol-function 'triage-api-request-sync)
                 (lambda (&rest _args)
                   (setq sync-called t)
                   '((engine . "omp")
                     (default . "provider/default")
                     (models . (((selector . "provider/default")
                                 (name . "Default model")))))))
                ((symbol-function 'triage-api-request)
                 (lambda (&rest args)
                   (setq async-then (plist-get (cddr args) :then))))
                ((symbol-function 'completing-read)
                 (lambda (&rest _args)
                   (setq prompt-called t)
                   "Default (Default model)"))
                ((symbol-function 'triage-launch--draw) #'ignore))
        (triage-launch-set-model)
        (should-not sync-called)
        (should async-then)
        (should-not prompt-called)
        (funcall async-then
                 '((engine . "omp")
                   (default . "provider/default")
                   (models . (((selector . "provider/default")
                               (name . "Default model"))))))
        (should prompt-called)))))

(ert-deftest triage-launch-test-model-offers-a-key-for-the-top-models ()
  "The Model row offers the catalog's top models by one key."
  (with-temp-buffer
    (triage-launch-mode)
    (setq triage-launch--kind 'compose
          triage-launch--engine "omp"
          triage-launch--catalogs
          '(("omp" (engine . "omp")
                   (default . "provider/default")
                   (top . ("@opus" "provider/fast" "gone/model"))
                   (models . (((selector . "provider/default") (name . "Default model"))
                              ((selector . "@opus") (name . "Opus"))
                              ((selector . "provider/fast") (name . "Fast")))))))
    (let (labels)
      (cl-letf (((symbol-function 'triage-launch--draw) #'ignore)
                ((symbol-function 'read-multiple-choice)
                 (lambda (_prompt choices)
                   (setq labels (mapcar (lambda (choice) (nth 1 choice)) choices))
                   (cl-find "provider/fast" choices :key (lambda (c) (nth 1 c)) :test #'equal)))
                ((symbol-function 'completing-read)
                 (lambda (&rest _) (error "Search asked before it was picked"))))
        (triage-launch-set-model))
      (should (equal labels
                     '("@opus" "provider/fast" "Search")))
      (should (equal triage-launch--model "provider/fast")))))

(ert-deftest triage-launch-test-quick-model-default-key-keeps-the-daemon-default ()
  "Picking the daemon default's own key leaves the model unset."
  (with-temp-buffer
    (triage-launch-mode)
    (setq triage-launch--kind 'compose
          triage-launch--engine "omp"
          triage-launch--model "@opus"
          triage-launch--catalogs
          '(("omp" (engine . "omp")
                   (default . "provider/default")
                   (top . ("provider/default" "@opus"))
                   (models . (((selector . "provider/default") (name . "Default model"))
                              ((selector . "@opus") (name . "Opus")))))))
    (cl-letf (((symbol-function 'triage-launch--draw) #'ignore)
              ((symbol-function 'read-multiple-choice)
               (lambda (_prompt choices)
                 (cl-find "provider/default" choices :key (lambda (c) (nth 1 c)) :test #'equal))))
      (triage-launch-set-model))
    (should-not triage-launch--model)))

(ert-deftest triage-launch-test-model-search-asks-over-every-model ()
  "Search in the Model quick picks asks over every model."
  (with-temp-buffer
    (triage-launch-mode)
    (setq triage-launch--kind 'compose
          triage-launch--engine "omp"
          triage-launch--catalogs
          '(("omp" (engine . "omp")
                   (default . "provider/default")
                   (top . ("@opus" "provider/fast" "gone/model"))
                   (models . (((selector . "provider/default") (name . "Default model"))
                              ((selector . "@opus") (name . "Opus"))
                              ((selector . "provider/fast") (name . "Fast")))))))
    (let (searched)
      (cl-letf (((symbol-function 'triage-launch--draw) #'ignore)
                ((symbol-function 'read-multiple-choice)
                 (lambda (_prompt choices)
                   (car (last choices))))
                ((symbol-function 'completing-read)
                 (lambda (&rest _) (setq searched t) "@opus")))
        (triage-launch-set-model))
      (should searched)
      (should (equal triage-launch--model "@opus")))))

(ert-deftest triage-launch-test-model-without-quick-picks-asks-over-every-model ()
  "A catalog with no top models goes straight to the completion."
  (dolist (catalog
           (list
            '((engine . "omp")
              (default . "provider/default")
              (models . (((selector . "provider/default") (name . "Default model"))
                         ((selector . "@opus") (name . "Opus")))))
            '((engine . "omp")
              (default . "provider/default")
              (top . ())
              (models . (((selector . "provider/default") (name . "Default model"))
                         ((selector . "@opus") (name . "Opus")))))))
    (with-temp-buffer
      (triage-launch-mode)
      (setq triage-launch--kind 'compose
            triage-launch--engine "omp"
            triage-launch--catalogs (list (cons "omp" catalog)))
      (let (quick searched)
        (cl-letf (((symbol-function 'triage-launch--draw) #'ignore)
                  ((symbol-function 'read-multiple-choice)
                   (lambda (&rest _) (setq quick t)))
                  ((symbol-function 'completing-read)
                   (lambda (&rest _) (setq searched t) "@opus")))
          (triage-launch-set-model))
        (should-not quick)
        (should searched)
        (should (equal triage-launch--model "@opus"))))))
(ert-deftest triage-launch-test-context-opens-a-dispatch-sheet ()
  "A context launch opens a Dispatch sheet on Plan into and Fix."
  (let ((buffer (get-buffer-create triage-launch--context-buffer))
        catalog-engine)
    (with-current-buffer buffer
      (triage-launch-mode)
      (setq triage-launch--executor "old-model"
            triage-launch--executor-thinking "high"))
    (unwind-protect
        (cl-letf (((symbol-function 'triage-launch--load-tmux-sessions) #'ignore)
                  ((symbol-function 'triage-launch--with-catalog)
                   (lambda (engine _fn) (setq catalog-engine engine)))
                  ((symbol-function 'pop-to-buffer) #'ignore))
          (triage-launch-context "Org: Child\n\nChild body\n" "/tmp/" "ompsdk")
          (with-current-buffer buffer
            (should (eq triage-launch--kind 'context))
            (should-not triage-launch--mode)
            (should (equal (triage-launch--effective-mode) "plan-into"))
            (should (equal triage-launch--task "fix"))
            (should (equal (triage-launch--body) ""))
            (should (equal triage-launch--cwd "/tmp/"))
            (should (equal triage-launch--engine "ompsdk"))
            (should-not triage-launch--executor)
            (should-not triage-launch--executor-thinking)
            (should (= (point) (point-min))))
          (should (equal catalog-engine "ompsdk")))
      (when (buffer-live-p buffer)
        (kill-buffer buffer)))))

(ert-deftest triage-launch-test-context-keeps-an-unsent-direction ()
  "Another context replaces a typed direction only after confirmation."
  (let ((buffer (get-buffer-create triage-launch--context-buffer)))
    (unwind-protect
        (cl-letf (((symbol-function 'triage-launch--load-tmux-sessions) #'ignore)
                  ((symbol-function 'triage-launch--with-catalog) #'ignore)
                  ((symbol-function 'pop-to-buffer) #'ignore))
          (triage-launch-context "Org: First\n" "/tmp/")
          (with-current-buffer buffer
            (triage-launch--set-body "Unsent direction"))
          (triage-launch-context "Org: First\n" "/tmp/")
          (with-current-buffer buffer
            (should (equal (triage-launch--body) "Unsent direction")))
          (cl-letf (((symbol-function 'y-or-n-p) (lambda (&rest _) nil)))
            (should-error (triage-launch-context "Org: Second\n" "/tmp/")
                          :type 'user-error))
          (with-current-buffer buffer
            (should (equal triage-launch--context "Org: First\n"))
            (should (equal (triage-launch--body) "Unsent direction")))
          (cl-letf (((symbol-function 'y-or-n-p) (lambda (&rest _) t)))
            (triage-launch-context "Org: Second\n" "/tmp/"))
          (with-current-buffer buffer
            (should (equal triage-launch--context "Org: Second\n"))
            (should (equal (triage-launch--body) ""))))
      (when (buffer-live-p buffer)
        (kill-buffer buffer)))))

(ert-deftest triage-launch-test-context-submit-sends-note-and-dispatch-mode ()
  "A context Dispatch posts the context as the prompt and the body as its note."
  (with-temp-buffer
    (triage-launch-test--sheet 'context "goal" "act")
    (triage-launch--set-body "  ")
    (let (body)
      (cl-letf (((symbol-function 'triage-api-request)
                 (lambda (_method _path &rest args)
                   (setq body (plist-get args :body))
                   'process)))
        (triage-launch-submit))
      (should (equal (alist-get 'prompt body) "Org: Child\n"))
      (should (equal (alist-get 'mode body) "goal"))
      (should (equal (alist-get 'task body) "act"))
      (should (equal (alist-get 'note body) "")))))

(ert-deftest triage-launch-test-cancel-keeps-a-new-session-prompt ()
  "Cancel on a New session hides the sheet and keeps its prompt."
  (let ((buffer (get-buffer-create triage-launch--compose-buffer)))
    (unwind-protect
        (progn
          (with-current-buffer buffer
            (triage-launch-test--sheet 'compose "goal" "fix")
            (triage-launch-edit)
            (insert "Unsent prompt"))
          (switch-to-buffer buffer)
          (triage-launch-cancel)
          (should (buffer-live-p buffer))
          (with-current-buffer buffer
            (should (equal (triage-launch--body) "Unsent prompt"))))
      (when (buffer-live-p buffer)
        (kill-buffer buffer)))))

(ert-deftest triage-launch-test-new-session-repairs-invalid-mode ()
  "A remembered non-string mode resets to Plan into."
  (let ((buffer (get-buffer-create triage-launch--compose-buffer))
        (triage-launch--last-compose-mode '((mode . "plan"))))
    (unwind-protect
        (cl-letf (((symbol-function 'triage-launch--load-tmux-sessions) #'ignore)
                  ((symbol-function 'triage-launch--with-catalog) #'ignore)
                  ((symbol-function 'pop-to-buffer) #'ignore))
          (triage-new-session)
          (with-current-buffer buffer
            (should-not triage-launch--mode)
            (should-not triage-launch--last-compose-mode)
            (should (equal (triage-launch--effective-mode) "plan-into"))
            (should (= (point) (point-max)))))
      (when (buffer-live-p buffer)
        (kill-buffer buffer)))))

(ert-deftest triage-launch-test-new-session-opens-without-waiting-for-the-daemon ()
  "New session opens at once and fills its tmux lists when the daemon answers."
  (let ((buffer (get-buffer-create triage-launch--compose-buffer))
        sync-called tmux-then)
    (unwind-protect
        (cl-letf (((symbol-function 'triage-api-request-sync)
                   (lambda (&rest _args)
                     (setq sync-called t)
                     nil))
                  ((symbol-function 'triage-api-request)
                   (lambda (_method path &rest args)
                     (when (equal path "/v1/tmux-sessions")
                       (setq tmux-then (plist-get args :then)))))
                  ((symbol-function 'triage-launch--with-catalog) #'ignore)
                  ((symbol-function 'pop-to-buffer) #'ignore))
          (triage-new-session)
          (should-not sync-called)
          (should tmux-then)
          (funcall tmux-then '((sessions . ("main" "work"))
                               (default . "main")
                               (directories . ("/tmp/"))))
          (with-current-buffer buffer
            (should (equal triage-launch--tmux-sessions '("main" "work")))
            (should (equal triage-launch--tmux-default "main"))
            (should (equal triage-launch--directories '("/tmp/")))))
      (when (buffer-live-p buffer)
        (kill-buffer buffer)))))

(ert-deftest triage-launch-test-unpicked-mode-is-plan-into ()
  "An unpicked mode is Plan into, on every engine and before a catalog loads."
  (with-temp-buffer
    (triage-launch-mode)
    (setq triage-launch--catalogs nil
          triage-launch--engine "omp")
    (triage-launch--set-mode nil)
    (should (equal (triage-launch--effective-mode) "plan-into"))
    (setq triage-launch--catalogs
          '(("ompsdk" (engine . "ompsdk") (default_mode . "plan-into"))
            ("omp" (engine . "omp") (default_mode . "plan-into"))))
    (should (equal (triage-launch--effective-mode) "plan-into"))
    (setq triage-launch--engine "ompsdk")
    (triage-launch--set-mode "plan")
    (setq triage-launch--engine "omp")
    (should (equal (triage-launch--effective-mode) "plan"))))

(ert-deftest triage-launch-test-submit-hides-the-sheet-before-the-daemon-answers ()
  "Submit hides the sheet at once, and a failure brings it back with its text."
  (let ((buffer (get-buffer-create triage-launch--compose-buffer))
        (triage-launch--last-compose-mode "goal")
        calls args sync-error)
    (unwind-protect
        (cl-letf (((symbol-function 'triage-start-session)
                   (lambda (&rest new-args)
                     (setq calls (1+ (or calls 0)))
                     (when sync-error
                       (error "Bad request"))
                     (setq args new-args)
                     'process)))
          (with-current-buffer buffer
            (triage-launch-mode)
            (setq triage-launch--kind 'compose
                  triage-launch--mode '((mode . "plan")))
            (insert "Do the task"))
          (switch-to-buffer buffer)
          (with-current-buffer buffer
            (triage-launch--submit-session))
          (should (= calls 1))
          (should (equal (plist-get (cdr args) :mode) "plan-into"))
          (should (equal (plist-get (cdr args) :task) "fix"))
          (should-not (plist-get (cdr args) :note))
          (should-not (get-buffer-window buffer))
          (should-not (get-buffer triage-launch--compose-buffer))
          (funcall (plist-get (cdr args) :else) 422 "bad mode")
          (should (eq (get-buffer triage-launch--compose-buffer) buffer))
          (should (get-buffer-window buffer))
          (with-current-buffer buffer
            (should (equal (triage-launch--body) "Do the task"))
            (setq sync-error t)
            (should-error (triage-launch--submit-session))
            (should (equal (buffer-name) triage-launch--compose-buffer))
            (setq sync-error nil)
            (triage-launch--submit-session))
          (should (= calls 3))
          (funcall (plist-get (cdr args) :then) '((pane . "%1")))
          (should-not (buffer-live-p buffer)))
      (when (buffer-live-p buffer)
        (kill-buffer buffer)))))

(ert-deftest triage-launch-test-start-session-sends-null-for-an-unpicked-mode ()
  (let (body)
    (cl-letf (((symbol-function 'triage-api-request)
               (lambda (&rest args)
                 (setq body (plist-get (cddr args) :body))))
              ((symbol-function 'triage-launch--effective-mode) (lambda () "plan-into")))
      (triage-start-session "Task")
      (should (eq (alist-get 'mode body) :null)))))

(ert-deftest triage-launch-test-start-session-sends-home-directory-as-tilde ()
  "A home directory goes to the daemon as a tilde path."
  (let (body)
    (cl-letf (((symbol-function 'triage-api-request)
               (lambda (&rest args)
                 (setq body (plist-get (cddr args) :body))))
              ((symbol-function 'triage-launch--effective-mode) (lambda () "plan-into")))
      (triage-start-session "Task" :cwd (expand-file-name "~/Documents/orgstuff/"))
      (should (equal (alist-get 'cwd body) "~/Documents/orgstuff/")))))

(ert-deftest triage-launch-test-start-session-rejects-structured-mode ()
  "The session API rejects a structured or retired mode and an unknown task."
  (let (called)
    (cl-letf (((symbol-function 'triage-api-request)
               (lambda (&rest _) (setq called t))))
      (should-error
       (triage-start-session "Task" :mode '((mode . "goal")))
       :type 'user-error)
      (should-error (triage-start-session "Task" :mode "act") :type 'user-error)
      (should-error (triage-start-session "Task" :task "bogus") :type 'user-error)
      (should-not called))))
(ert-deftest triage-launch-test-start-session-reuses-request-id-until-success ()
  "The same launch body reuses one request id and a changed body mints another."
  (with-temp-buffer
    (let (bodies thens)
      (cl-letf (((symbol-function 'triage-api-request)
                 (lambda (&rest args)
                   (push (plist-get (cddr args) :body) bodies)
                   (push (plist-get (cddr args) :then) thens)))
                ((symbol-function 'triage-launch--effective-mode) (lambda () "act")))
        (triage-start-session "Task")
        (triage-start-session "Task")
        (let ((first (alist-get 'request_id (car (last bodies))))
              (second (alist-get 'request_id (car bodies))))
          (should (stringp first))
          (should (equal first second))
          (funcall (car thens) '((pane . "%1")))
          (triage-start-session "Task")
          (should (stringp (alist-get 'request_id (car bodies))))
          (should-not (equal first (alist-get 'request_id (car bodies)))))))))

(ert-deftest triage-launch-test-reload-gives-a-held-keymap-its-new-keys ()
  "`triage-reload' brings a key into the keymap object a drawn sheet holds."
  (with-temp-buffer
    (triage-launch-test--sheet 'dispatch "goal" "fix")
    (let ((map triage-launch-options-map))
      (unwind-protect
          (progn
            (keymap-unset map "T" t)
            (goto-char (point-min))
            (should-not (eq (key-binding "T") #'triage-launch-set-task))
            (triage-reload)
            (should (eq triage-launch-options-map map))
            (should (eq (key-binding "T") #'triage-launch-set-task)))
        (keymap-set triage-launch-options-map "T" #'triage-launch-set-task)))))

(ert-deftest triage-launch-test-reload-finishes-without-a-dropped-file ()
  "`triage-reload' passes over a file that left the client since it loaded."
  (let* ((dir (file-name-directory (symbol-file 'triage-reload 'defun)))
         (load-history (append load-history (list (list (concat dir "triage-gone.el"))))))
    (should (equal (triage-reload) "Reloaded Triage"))))

(ert-deftest triage-launch-test-executor-default-names-the-daemon-executor ()
  "The Exec model Default row names the daemon's execution model."
  (with-temp-buffer
    (triage-launch-mode)
    (setq triage-launch--engine "ompsdk"
          triage-launch--catalogs
          '(("ompsdk" (engine . "ompsdk")
             (default_executor . "p/m")
             (models . (((selector . "p/m") (name . "P M")))))))
    (should (equal (triage-launch--executor-default) "Default (P M)"))
    (setq triage-launch--catalogs
          '(("ompsdk" (engine . "ompsdk") (default_executor . "provider/other"))))
    (should (equal (triage-launch--executor-default) "Default (provider/other)"))
    (setq triage-launch--catalogs '(("ompsdk" (engine . "ompsdk"))))
    (should (equal (triage-launch--executor-default) "Default (omp smol role)"))))

(ert-deftest triage-launch-test-a-pane-card-dispatches-on-the-last-pick ()
  "A tmux card opens on the engine last picked, and a session card on its own."
  (let ((buffer (get-buffer-create triage-launch--dispatch-buffer))
        (triage-launch--last-dispatch-engine nil))
    (unwind-protect
        (cl-letf (((symbol-function 'triage-launch--with-catalog) #'ignore)
                  ((symbol-function 'triage-queue-find) #'ignore)
                  ((symbol-function 'pop-to-buffer) #'ignore))
          (triage-launch-dispatch
           '((id . "pane") (kind . info) (title . "Pane") (source (pane . "%5")))
           nil "act")
          (with-current-buffer buffer
            (should-not triage-launch--engine)
            (should (equal (triage-launch--effective-mode) "plan-into")))
          (dolist (engine '("ompsdk" "dsh"))
            (triage-launch-dispatch
             `((id . "session") (kind . info) (title . "Session") (engine . ,engine)
               (source (uri . ,(concat engine "://session/abc"))))
             "plan" "act")
            (with-current-buffer buffer
              (should (equal triage-launch--engine engine))
              (should (equal (triage-launch--effective-mode) "plan")))))
      (when (buffer-live-p buffer)
        (kill-buffer buffer)))))

(defconst triage-launch-test--image-fixture
  (expand-file-name "../../tests/fixtures/image_request.json"
                    (file-name-directory
                     (or load-file-name buffer-file-name default-directory)))
  "The image object both clients send, which the daemon's tests also read.")

;; The daemon's test reads the same fixture. Drift between the sheet and the daemon fails a test.
(ert-deftest triage-launch-test-image-json-matches-the-shared-fixture ()
  "An attached PNG goes out as the image object in the shared fixture."
  (let* ((dir (make-temp-file "triage-image-" t))
         (file (expand-file-name "shot.png" dir)))
    (unwind-protect
        (progn
          (let ((coding-system-for-write 'binary))
            (write-region (unibyte-string #x89 ?P ?N ?G #x0d #x0a #x1a #x0a)
                          nil file nil 'silent))
          (should (equal (json-parse-string
                          (triage-api--encode
                           (triage-launch--image-json
                            (triage-launch--file-image file)))
                          :object-type 'alist)
                         (with-temp-buffer
                           (insert-file-contents triage-launch-test--image-fixture)
                           (json-parse-buffer :object-type 'alist)))))
      (delete-directory dir t))))

(provide 'triage-launch-test)
;;; triage-launch-test.el ends here

