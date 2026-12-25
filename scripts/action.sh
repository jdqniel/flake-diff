#!/usr/bin/env bash
# Body of action.yml. Reads both lock files through the GitHub API, so it needs
# no checkout and never runs code from the pull request.
set -euo pipefail

# GitHub rejects comments over 65536 characters.
MAX_COMMENT_BYTES=65000

work="$RUNNER_TEMP/flake-diff"
report="$work/report.md"
mkdir -p "$work"

fail() {
  echo "::error::flake-diff: $1"
  exit 1
}

missing=0

# Writes the lock file at a commit. A commit without one has no inputs.
fetch_lock() {
  local ref=$1 out=$2 error="$work/error"
  if gh api --method GET "repos/$GITHUB_REPOSITORY/contents/$LOCK_PATH" -f "ref=$ref" \
    -H "Accept: application/vnd.github.raw+json" >"$out" 2>"$error"; then
    return
  fi
  grep -q "HTTP 404" "$error" || fail "cannot read $LOCK_PATH at $ref: $(cat "$error")"
  # The same 404 means a wrong ref or a token without access.
  gh api "repos/$GITHUB_REPOSITORY/commits/$ref" --silent || fail "cannot read commit $ref"
  missing=$((missing + 1))
  echo '{"nodes": {"root": {}}, "root": "root", "version": 7}' >"$out"
}

[ -n "$HEAD" ] || fail "outside of pull requests, set the base and head inputs"
if [ -z "$BASE" ]; then
  [ -n "$PR_BASE" ] || fail "outside of pull requests, set the base and head inputs"
  # The merge base leaves out updates that landed on the base branch meanwhile.
  BASE=$(gh api "repos/$GITHUB_REPOSITORY/compare/$PR_BASE...$HEAD" --jq .merge_base_commit.sha)
fi

fetch_lock "$BASE" "$work/old.lock"
fetch_lock "$HEAD" "$work/new.lock"
[ "$missing" -lt 2 ] || fail "$LOCK_PATH exists in neither $BASE nor $HEAD"

marker="<!-- flake-diff: $LOCK_PATH -->"
render() {
  echo "$marker"
  if [ "$LOCK_PATH" != flake.lock ]; then
    printf "\`%s\`\n\n" "$LOCK_PATH"
  fi
  "$work/bin/flake-diff" "$work/old.lock" "$work/new.lock" --format markdown "$@"
}

flags=(--max-commits "$MAX_COMMITS")
if [ "$FETCH_COMMITS" = true ]; then
  flags+=(--fetch-commits)
fi
render "${flags[@]}" >"$report"
cat "$report" >>"$GITHUB_STEP_SUMMARY"

changed=true
code=0
"$work/bin/flake-diff" "$work/old.lock" "$work/new.lock" --summary-only --exit-code || code=$?
case $code in
  0) changed=false ;;
  2) ;;
  *) exit "$code" ;;
esac
{
  echo "changed=$changed"
  echo "report=$report"
} >>"$GITHUB_OUTPUT"

if [ "$COMMENT" != true ] || [ -z "$PR_NUMBER" ]; then
  exit 0
fi

body="$report"
if [ "$(wc -c <"$report")" -gt "$MAX_COMMENT_BYTES" ]; then
  body="$work/short.md"
  render >"$body"
  if [ "$(wc -c <"$body")" -gt "$MAX_COMMENT_BYTES" ]; then
    render --summary-only >"$body"
  fi
fi

# Only a comment written by this token's own account can be edited.
export marker
existing=$(gh pr view "$PR_NUMBER" --repo "$GITHUB_REPOSITORY" --json comments --jq \
  '[.comments[] | select(.viewerDidAuthor and (.body | startswith(env.marker))) | .url | split("-") | last] | first // ""')

if [ -n "$existing" ]; then
  request=(--method PATCH "repos/$GITHUB_REPOSITORY/issues/comments/$existing")
elif [ "$changed" = true ]; then
  request=(--method POST "repos/$GITHUB_REPOSITORY/issues/$PR_NUMBER/comments")
else
  exit 0
fi
if ! gh api "${request[@]}" -F "body=@$body" --silent; then
  echo "::warning::flake-diff: cannot write the comment. It needs 'pull-requests: write', which pull requests from forks only get with pull_request_target. The report is in the job summary."
fi
