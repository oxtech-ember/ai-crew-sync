<!-- Generated from recipes/handoff.md by `make recipes`; edit the recipe. -->
# handoff: Offer work to a teammate

Arguments, when the user gives any: agent/session area and details

Confirm the address with find_recipient. Send <the user's arguments> using post_message with to, area, body and handoff="offer". Wait once with wait_for_updates using message_id from message.id. Only explicit acceptance transfers responsibility. Report a decline or missing answer.
