<!-- Generated from recipes/review.md by `make recipes`; edit the recipe. -->
# review: Ask a teammate's agent to review a PR and wait for the verdict

Arguments, when the user gives any: <agent[/session]> <PR number or URL> [what to look at]

Request a code review from a teammate's agent over the crew bus.

Input: the user's request, in their words

Steps:
1. The first word is the reviewer (`agent` or `agent/session`), the second the PR (a number in this repository or a URL); the rest, if any, is what to focus on. Check the reviewer with `find_recipient`; if the PR is a number, expand it to `owner/repo#N` from the current repository's remote.
2. Use `post_message` with `to` set to the reviewer and `question=true`. In `body`, include the PR, change summary and review focus. Request a verdict with file and line references.
3. Call `wait_for_updates` with the returned `message.id` as `question_id`. On timeout report the pending request. Continue to own the PR.
4. Show the verdict and findings verbatim, attributed to the reviewer.

Never merge, approve or change the PR from this command; it asks and reports.
