---
description: Offer work to a teammate
argument-hint: "agent/session area and details"
---

Confirm the address with find_recipient. Send $ARGUMENTS using post_message with to, area, body and handoff="offer". Wait once with wait_for_updates using message_id from message.id. Only explicit acceptance transfers responsibility. Report a decline or missing answer.
