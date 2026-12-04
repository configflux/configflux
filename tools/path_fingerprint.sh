#!/usr/bin/env bash
# Path fingerprint: reads text on stdin and prints the sorted unique first path
# segments of every token that contains a '/'. A token is a maximal run of
# [A-Za-z0-9_./-]. A leading './' is stripped; empty or dots-only segments are
# skipped. Prints nothing when no token matches. Always exits 0.
# Used by /cycle to decide which candidate tasks may run in parallel.
tr -c 'A-Za-z0-9_./-' '\n' \
  | grep '/' \
  | sed -e 's#^\(\./\)\{1,\}##' -e 's#/.*$##' \
  | grep -v -E '^\.*$' \
  | sort -u
exit 0
