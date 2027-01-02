<!-- Generated from recipes/who.md by `make recipes`; edit the recipe. -->
# who: Who is on the bus right now, on what, and how to address each window

Arguments, when the user gives any: [agent]

Show me who is around on the crew bus.

Input: the user's request, in their words

Call `find_recipient` once. If given a handle, pass it as `agent`.
Group the returned sessions by agent, online first. Show address, project, role, activity and attention.
Flag shared addresses (`exact=false`) and offline agents. Do not send anything.
