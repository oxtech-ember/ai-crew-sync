<!-- Generated from recipes/handoff.md by `make recipes`; edit the recipe. -->
# handoff: Offer a task you hold to a teammate and release it only after they accept

Arguments, when the user gives any: <task-key> <agent[/session]> [what is left]

Offer my task to a teammate so the work continues without a meeting.

Input: the user's request, in their words

Steps:
1. The first word is the task key, the second the teammate (`agent` or `agent/session`); the rest, if any, is what is left to do. Check the teammate exists with `find_recipient` (and the session with `find_recipient` when given); if not, ask me instead of guessing.
2. Call `get_task` and confirm I hold it. If I do not, say who does and stop.
3. Write the state down: call `set_note` with `scope` = `handoff`, `key` = the task key exactly as it is, and a value with three parts: what is done, what is left (from the input, or ask me), and where things are (branch, PR, files). Show me the value first if anything in it is a guess. If the write fails, stop here and tell me.
4. Offer it: `post_message` with `to` = the teammate, `handoff: "offer"`, `area` = the task key (shorten it to 120 characters if needed), and a body that names the task and the note (`get_note`, scope `handoff`, key `<task key>`).
5. Wait once with `wait_for_updates` (`scope: "inbox"`, `kinds: ["message"]`), then `read_messages` with `scope: "inbox"`.
   - `crew_handoff: "accept"` in reply to the offer: call `release_task`, then tell the teammate with `post_message` that the task is free to claim.
   - `decline`: tell me the reason. The task stays mine.
   - No answer: the task and the claim stay mine. Tell me the offer is pending and how to take it back (`handoff: "withdraw"` with `reply_to` = the offer id).

Confirm with the note reference, the offer's message id and who is responsible now. Never release the task before an acceptance.
