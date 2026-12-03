#!/bin/bash
# hushrun for Claude Code on the web: paste this as the environment's Setup script. Setup runs once
# and the environment's sessions start from the disk it leaves, so whatever it pulls is there from
# a session's first second. It sees none of the environment's variables and no Network secret: a
# public repository's stores come down here with no credential; a private one's come with the
# session-start hook (`hushrun init --agent-clouds claude-code`). Never put a token in this script.
# It always exits 0.
repo=$(git rev-parse --show-toplevel 2>/dev/null)
for dir in /home/user/*/; do [ -n "$repo" ] || [ ! -d "${dir}.git" ] || repo=$dir; done
cd "${repo:-.}" || true
command -v hushrun >/dev/null 2>&1 || curl --proto '=https' --tlsv1.2 -LsSf https://github.com/hushrun/hushrun/releases/latest/download/hushrun-installer.sh | env HUSHRUN_UNMANAGED_INSTALL=/usr/local/bin INSTALLER_NO_MODIFY_PATH=1 sh
command -v hushrun >/dev/null 2>&1 || exit 0
hushrun build pull; pulled=$?
hushrun packages pull; packaged=$?
# Your install command, through the package store: edit it.
[ ! -f package-lock.json ] || hushrun packages exec -- npm ci
hushrun fetch; fetched=$?
hushrun hook record claude-setup "build-pull=$pulled" "packages-pull=$packaged" "fetch=$fetched" >/dev/null 2>&1
exit 0
