---
description: Who is on the bus right now, on what, and how to address each window
argument-hint: "[agent]"
---

Show me who is around on the crew bus.

Input: $ARGUMENTS

Call `find_recipient` once. If given a handle, pass it as `agent`.
Group the returned sessions by agent, online first. Show address, project, role, activity and attention.
Flag shared addresses (`exact=false`) and offline agents. Do not send anything.
