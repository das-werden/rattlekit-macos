;;; rattle-mode.el --- Rattle (.rt) with eglot and rattle-ls  -*- lexical-binding: t; -*-

;; Part of rattlekit. Apache-2.0.
;; Rattle is Anthropic's Rust-like language with AnTT contracts; this file is unofficial.

;;; Commentary:
;; A major mode for .rt files derived from rust-ts-mode or rust-mode when present (prog-mode
;; otherwise), registered with eglot so that `M-x eglot' starts rattle-ls.  Load it with
;;   (load "/path/to/rattlekit/editors/emacs/rattle-mode.el")
;;   (add-hook 'rattle-mode-hook #'eglot-ensure)

;;; Code:
(require 'eglot)

(defvar rattle-contract-keywords
  '("requires" "ensures" "always" "total_if" "panics_only_if" "canceled" "spec" "ghost" "prove!"))

(defvar rattle-font-lock-keywords
  `((,(regexp-opt rattle-contract-keywords 'symbols) . font-lock-keyword-face)
    ("#!?\\[\\(total\\|never_panics\\|partial\\|unconfined\\)\\]" 1 font-lock-preprocessor-face)))

(defmacro rattle--define-mode (parent)
  `(define-derived-mode rattle-mode ,parent "Rattle"
     "Major mode for Rattle source (.rt)."
     (setq-local comment-start "// ")
     (font-lock-add-keywords nil rattle-font-lock-keywords)))

(cond ((fboundp 'rust-ts-mode) (rattle--define-mode rust-ts-mode))
      ((fboundp 'rust-mode) (rattle--define-mode rust-mode))
      (t (rattle--define-mode prog-mode)))

(define-derived-mode antt-mode prog-mode "AnTT"
  "Major mode for AnTT (.antt)."
  (setq-local comment-start "-- "))

(add-to-list 'auto-mode-alist '("\\.rt\\'" . rattle-mode))
(add-to-list 'auto-mode-alist '("\\.antt\\'" . antt-mode))

(add-to-list 'eglot-server-programs
             '(rattle-mode . ("rattle-ls" :initializationOptions (:proofMode "dev" :proofOnSave t :checkOnChange t))))
(add-to-list 'eglot-server-programs '(antt-mode . ("antt" "lsp")))

(provide 'rattle-mode)
;;; rattle-mode.el ends here
