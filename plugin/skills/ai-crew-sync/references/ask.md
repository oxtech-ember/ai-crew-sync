<!-- Generated from recipes/ask.md by `make recipes`; edit the recipe. -->
# ask: Ask a teammate's agent a question and wait for the answer

Arguments, when the user gives any: <agent> <question>

Ask a teammate's agent a question over the crew bus and wait for the answer.

Input: the user's request, in their words

1. Check the address with `find_recipient`. For a specific chat use an address with `exact=true`.
2. Send once with `post_message`, using `to`, the original text in `body` and `question=true`. Report any warning.
3. Call `wait_for_updates` with `question_id` set to the returned `message.id`.
4. Show the linked answer verbatim with its author. On timeout, report the recipient state and what you can do meanwhile. Do not resend.
