#!/usr/bin/env bash
# The runner also has third-party feeds (e.g. packages.microsoft.com).
# A 403 from one of those can abort setup before we install any packages.
# These jobs only need Ubuntu's own archives, including security updates.
set -euo pipefail
sources=/etc/apt/sources.list.d/ubuntu.sources
if [[ -s "$sources" ]]; then
  # Keep the runner's other cached lists intact for subsequent steps.
  exec sudo apt-get -o Dir::Etc::sourcelist="$sources" \
    -o Dir::Etc::sourceparts=- -o APT::Get::List-Cleanup=false update "$@"
fi

# Older images can still have the traditional sources.list layout.
exec sudo apt-get update "$@"
