# AGENTS.md

Every time you install a new `~/.local/bin/triage` or restart `triage.service` onto a new build, copy the Emacs client, reload each Emacs and check the hashes, per `README.md` under Development. Do it even when you changed nothing under `emacs/`. The deploy is not finished, and must not be reported finished, until the daemon's `emacs` hash from `/v1/queue` equals the hash every Emacs that uses it loads.

The load directory `~/Documents/projects/triage/emacs` is a shared checkout that cannot follow master. Treat it as a deploy target. Never commit, stash, restore or check out its deployed `emacs/*.el`, and never run `make -C emacs compile` there.
